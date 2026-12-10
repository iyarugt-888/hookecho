# Radar file formats — support matrix

What **Open radar volume** (Tools › Data & map, or drop files on the window) reads, what it does
not yet, and the evidence for each. Formats are recognised by content, never by file name; a
file that is none of these is refused with the list of what was looked for.

A radar's position can be set by hand on the page (Position); the frames then become a new file
radar at that position, and the file's own position stays beside it on the page, on the pane
stamp and in the export provenance (`position_as_recorded`, `position_used`).

Every opened file keeps a *source record* — the file's own identifiers, position, times, sweep
geometry, fields and units, attributes and processing history as written — and the notes on
what the app's plan-position model changed. Both appear on the Open radar volume page and in
the provenance of an analysis export.

| Format | Status | Decoder | Fixture and test | What the model changes |
| --- | --- | --- | --- | --- |
| NEXRAD Level II (Archive II, raw/gzip/bzip2 blocks) | **reads** | `wxdata::level2` via `radar_file` | `corpus/mayfield-2021-first-records.ar2`; KTLX Moore set (acceptance demo) | nothing; below-threshold and range-folded kept apart |
| NEXRAD Level II real-time chunks (`YYYYMMDD-HHMMSS-NNN-S/I/E`, Unidata chunks bucket) | **reads (Linux)**: a folder, a drop or a zip of one or more volumes' chunks | `radar_file::plan_chunks`, `open_volume` | `chunks/KTLX-370` (start + 049–055, real); full 55-chunk volume checked byte-identical to NOAA's `KTLX20261208_020320_V06` | missing chunks and a missing end chunk are named in the notes; no start chunk is refused with the reason |
| ODIM_H5 `PVOL`, `SCAN`, `AZIM` | **reads** | `wxdata::odim` | `bewid.h5` (KNMI/RMI), DWD single-tilt files | `undetect` and `nodata` drawn alike (counts kept); KDP in the PHI slot when no PHIDP |
| CF/Radial 1.x, NetCDF classic (CDF-1/CDF-2) | **reads** | `wxdata::ncread` + `cfradial_read` | HookEcho's own CF/Radial export, round-tripped | 16-bit repacking (step ≤ 0.01 unit, reported) |
| CF/Radial 1.x, NetCDF-4 | **reads** | `hdf5lite` + `cfradial_read` | Py-ART `example_cfradial_ppi.nc` (ARM XSAPR) | as above |
| CF/Radial 2 (group per sweep) | **reads the layout; not proven on a real file** | `cfradial_read` (groups with `azimuth`) | none — no CF/Radial 2 file from another tool is in the repository | as above |
| CF/Radial ragged (`n_gates_vary`) | reads | `cfradial_read` | none (code path only) | short rays padded with missing gates |
| Vaisala SIGMET/IRIS RAW | **reads** | `wxdata::sigmet` | Py-ART `example_sigmet_ppi.sigmet` (ARM XSAPR) | 1-byte VEL/WIDTH scaled by the Nyquist from wavelength and PRF; ray angle = mean of start/end; whole-second ray times |
| Universal Format (UF) | **reads** | `wxdata::uf` | Py-ART `example_uf_ppi.uf` (ARM XSAPR) | gate start → gate centre; whole-second ray times |
| Native RHI (CF/Radial, SIGMET/IRIS, UF, DORADE, Rainbow 5, GAMIC) | **opens in the native RHI view (Linux)** | `wxdata::rhi`, `ui::rhi_window` | Py-ART `example_cfradial_rhi.nc`, `example_sigmet_rhi.sigmet` | rays kept as measured; each panel cell reads the nearest ray within half the ray spacing and the gate under it; horizon-to-horizon sweeps draw the far side to the left. Mixed files keep their PPI sweeps on the timeline. Level II and ODIM RHI objects are not read |
| Vertically pointing / fixed beam | **opens in the time × height view (Linux)** | `wxdata::profiler`, `ui::profile_window` | synthetic stare sweeps and a DORADE `VER` round-trip file; no real profiler file | each column reads the ray nearest its time (within 1.5× the median ray spacing), each row the gate whose centre height (range · sin el) is under it; gaps stay empty; rays put in time order |
| Moving platform (per-ray position) | reads, drawn from the first ray's position; **per-sweep track on the source page** | `cfradial_read`, `dorade` (ASIB), `wxdata::platform` | synthetic DORADE airborne file | each sweep keeps its rays' positions; the source page lists every sweep's start → end, km moved, heading, ground speed and how far its rays were measured from the drawn position |
| Projected grid (Py-ART `write_grid`, Radx2Grid, CF gridded NetCDF) | **opens in the projected grid view (Linux); not proven on a real file** | `wxdata::grid`, `ui::grid_window` | a synthetic Py-ART-layout grid written by HookEcho's NetCDF writer | refused from the timeline (no rays); x/y/z (or x0/y0/z0) in m or km; origin from `origin_latitude`/`origin_longitude` or the `grid_mapping` variable; azimuthal equidistant and lat/lon placed, other projections recorded and shown in their own x/y; the height datum and per-level coverage are stated; only the first time of a multi-time field |
| DORADE (sweep files) | **reads from the specification; not proven on a real file** | `wxdata::dorade` | synthetic round-trip files only (big- and little-endian, HRD 8- and 16-bit run-length coding, CELV and CSFD cells, RHI, airborne ASIB) | value = stored/scale − bias; `bad_data` → below threshold; uneven CELV cells resampled to the median spacing (noted); CFAC corrections recorded, not applied; a moving platform is drawn from its first ray's ASIB position (noted). Sweep files named `swp.<time>.<radar>.<ms>.<angle>_<mode>_v<N>` in one folder are joined into one volume in time order |
| NEXRAD Level III products | local file import of radial products 94/99/153/154/159/161/163 and TDWR 180/182/186 (`.l3`, `.nids`, AWIPS-headed or bare); storm-attribute (58/59/141) and multi-tilt (134/135) products refused with a reason | `wxdata::level3_file` | `n0g_tlx.l3`, `n0c_tlx.l3` (real KTLX), `tz0_okc.l3` (real TDWR TOKC) | levels 0 (below threshold) and 1 (range folded) become missing with counts kept; every ray carries the product's volume start time, noted in the record |
| Gematronik / Leonardo Rainbow 5 (`.vol`, `.azi`, `.ele`) | **reads from the format descriptions; not proven on a real file** | `wxdata::rainbow` (own small XML reader) | synthetic round-trip files only (PPI volume, `ele` RHI, `qt`-compressed blobs, slice inheritance, a cut file) | value = min + code·(max−min)/2^depth (wradlib's convention), code 0 → below threshold; ray angle = mean of start/stop angles; one time per slice; one moment per file |
| GAMIC HDF5 (MURAN / ENIGMA) | **reads from the format descriptions; not proven on a real file** | `wxdata::gamic` | in-memory GAMIC layouts only (PPI and RHI scans, UV8 and UV16 moments); no HDF5 writer here to make a file | value = min + (code − 1)·(max − min)/(2^bits − 2), code 0 → below threshold; **ray angles placed evenly by `angle_step` and every ray takes the scan's time**, because the measured ones are in `ray_header`, a compound dataset `hdf5lite` does not read (stated in the notes) |
| Furuno SCN/SCNX | not read | — | none | — |
| NCAR MDV (polar) | not read | — | none | — |
| CSU-CHILL | not read | — | none | — |
| TDWR (Level II from NCEI) | not verified | Level II path | none | — |
| Zip, tar or `.tar.gz` of any of the above | **reads** | `open_volume` + `wxdata::tar` (ustar, GNU long names, pax paths; members read on demand; a `.tar.gz` is inflated again per member, capped at 512 MB, each capped like a file; `__MACOSX` and hidden files skipped; a zipped shapefile sent to GIS import) | `a_zip_of_volumes_opens_member_by_member_without_holding_them`, `tar_and_tar_gz_archives_open_member_by_member` | — |
| An http(s) URL to any of the above | **reads** | `open_volume::fetch` (512 MB cap before and after download) | loopback-server test `a_volume_downloaded_from_a_url_imports_and_an_error_status_is_reported` | — |

All fixtures named here are in `crates/wxdata/tests/data/` (Py-ART's under `pyart/`, with its
licence). Tests: `wxdata::radar_file::tests`, `wxdata::cfradial::tests`,
`wxdata::ncread::tests`, `wxdata::polar_build::tests`, and
`hookecho::open_volume::tests::cfradial_sigmet_and_uf_files_from_another_tool_import_together`.

Py-ART's UF and CF/Radial examples are the same XSAPR volume in two formats; imported together,
the second is reported as a duplicate of the first, not stacked on the timeline.

**Platform evidence:** the rows marked *reads* are proven by tests on the Linux container only.
The Windows, browser/WASM and Android pickers send the same bytes to the same decoder, but no run
on those platforms has been recorded for these formats.

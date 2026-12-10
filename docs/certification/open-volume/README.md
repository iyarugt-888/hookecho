# Open Radar Volume — first import-to-export slice (2026-12-09)

Goal item 1 ([research workstation roadmap](../../../roadmaps/research-workstation.md#1-open-radar-volume)).
Platform for everything below: **Linux cloud container, Mesa llvmpipe (software Vulkan)**, headless,
1500 × 900. Not a Windows, browser or Android run; those are recorded separately and are open.

## Operator workflow

1. **Tools › Data & map › Open radar volume**, then *Open files…* or (desktop) *Open folder…*;
   or *Open radar volume…* in the command palette or the Share menu; or drop files on the window. NEXRAD Level II (raw or gzip) and ODIM_H5
   (`PVOL`/`SCAN`) are recognised by content, not by name; any number, in any order.
2. The import runs in the background with a progress bar and **Cancel**. The *Open radar volume*
   page lists every file that did not open, with the reason; duplicates are skipped and named.
3. The volumes go on the **active pane** as a radar called `<code>-F` (`KTLX-F`), never the live
   radar of the same code. The timeline holds exactly those volumes, oldest first, by the time the
   file itself records; it never follows live, and other panes keep their own sites and feeds.
4. Scrub, step, play, inspect gates, cut sections, open 3D and export as for any archive volume.
5. The pane's corner carries the stamp `Source: <file>` / `<format> · <radar as written> · <time>`,
   so every screenshot, loop and analysis export of the view says where it came from. *Export
   analysis…* adds `source_files` to `provenance.json`: per file, its position, times, sweep
   geometry, quantities, missing-value conventions, conversion notes and original metadata.

## Acceptance demo — `app::open_volume::acceptance::gpu_open_radar_volume_import_to_export`

```
HOOKECHO_MOORE_DIR=<KTLX 2013-05-20 Level II> \
  cargo test -p hookecho --lib gpu_open_radar_volume_import_to_export -- --include-ignored
```

Two panes; pane 2 active, pane 1 on live KTLX (following). Three files are delivered through the
real drop path (`egui` `dropped_files`) out of time order: `KTLX20130520_200356_V06.gz`, a 4 KB
truncation of `…201229_V06.gz` and `…195941_V06.gz`. Result (all asserted):

| Check | Observed |
| --- | --- |
| Per-file errors | the truncated file: `Level II decode failed: decompress: data file IO error`; 2 of 3 opened |
| Observation order | frame 1 = 19:59:44Z (the file's own header; its name says 195941), frame 2 = 20:03:59Z |
| Pane / sibling | pane 2 `KTLX-F`, not following; pane 1 still `KTLX`, following live, before and after |
| Scan 1, 2D gate | strongest 0.5° gate 20–80 km at (−97.6167, 35.2998): **65.4 dBZ**, equal to the recorded gate |
| Scan 1, section | same gate in a 30 km section along the beam, at the 0.5° beam height: **63.9 dBZ** |
| Scan 2, 2D gate | (−97.5927, 35.3067): **67.4 dBZ**, equal to the recorded gate |
| Scan 2, section | **64.4 dBZ** (tolerance 8 dB: the section interpolates between beams and columns) |
| Export | `map.png` + `provenance.json`; pane 2 `source_files[0].file` = `KTLX20130520_200356_V06.gz`, `radar_as_written` = `KTLX`; pane 1 has none |

[provenance.json](provenance.json) is the export's provenance from that run.
[import-page-and-stamp.jpg](import-page-and-stamp.jpg): the page after the import (outcomes,
opened radar, the shown volume's source as recorded) and the two-line stamp in the pane corner.
The sibling pane is empty only because this container has no network.

## Regression coverage

| Test | What it holds |
| --- | --- |
| `wxdata::radar_file` (7) | content sniffing; ODIM record keeps source string, packing, `undetect`/`nodata` gate counts and `what/where/how`; truncated Level II opens with header and registry position; empty, truncated, foreign and byte-flipped files fail with a reason, never a panic; DWD single-sweep files of one volume join in elevation order; frames sort by observation time and duplicates are reported; a file radar never takes a live radar's identity |
| `open_volume::tests` (3 + 1 ignored) | an import reports every file (opened, failed, duplicate) across ODIM, Level II and junk; cancellation reads nothing more and says so; in-memory content is capped; peak memory (below) |
| `tz::tests::every_site_has_a_timezone` | file radars resolve a zone (the radar they name, else UTC) |
| `app::tests::app_rs_only_gets_smaller` | ceiling lowered 8957 → 8941 |

## Bounded memory — `open_volume::tests::importing_many_volumes_peaks_near_one_decode`

An import keeps each file's record, not its decoded volume; a frame is decoded again when shown and
the app's scan LRU is the only holder of decoded volumes. Importing all 13 Moore volumes
(105 MB of files) peaked **150 MB** over baseline against **141 MB** for decoding one (VmHWM, test
build, same container). Browser picks and drops have no path, so their bytes are held, up
to 768 MB per session; beyond that a file is refused with that reason. One file may be at most
512 MB; one import at most 2,000 files.

## Missing values and processing history — what is and is not preserved

- Level II below-threshold and range-folded gates stay distinct gate states.
- ODIM `undetect` (looked, no echo) and `nodata` (not scanned) both draw as no echo — the model has
  one state for both — but the record keeps each level and its gate count per quantity, and the
  page and provenance say so. Raw level 1 reads as range folded (ODIM has no folded level); this is
  stated on every ODIM record.
- Quantities the model has no slot for (`SQI`, `TH` beside `DBZH`, …) are named as kept in the
  file but not drawn; `U`-prefixed quantities are labelled unfiltered.
- ODIM root and first-dataset `what`/`where`/`how` attributes (task, software, dual-PRF settings
  where present) and Level II volume header and VCP are shown as written.

## 3D view of a file volume, orbited by hand

In the acceptance demo, after the linked replay, the 3D window is showing the opened file's
scan (`KTLX20130520_195944_F1`, from `KTLX20130520_195941_V06.gz`). A real pointer drag is then
sent through egui's raw input (press at the orbit view's centre, two moves, release), the same
path a mouse takes. The camera orbits (azimuth 30.0° → −18.0°, elevation 25.0° → 37.0°), and the
window still names the pane's file scan. Platform: Linux container, Mesa llvmpipe.

![3D of the file volume after the drag](3d-orbit.jpg)

**Turntable** (3D window › *Turntable*, a presentation effect): the camera orbits on its own at
8°/s for presenting or recording; a drag takes over and letting go resumes. In the same run,
with no input, one capture turned it from 342.0° to 341.5° on the file scan
(`the_turntable_turns_steadily_and_never_jumps` covers rate, wrap and stalls).

**Depth cue** (3D window › *Depth cue*, a presentation effect): echo at the far side of the
ray's path through the box is drawn darker (down to 45% of its colour), in Maximum, Translucent
and Lit modes alike. Colour only: what is kept, the values and every readout are unchanged.
The acceptance run captures the same settled view with and without it and asserts the picture
darkens (total light 124,779,520 → 124,671,944 on Linux, llvmpipe);
`the_depth_cue_darkens_only_the_far_side_and_is_bounded` covers the CPU mirror of the shader's
factor, and `every_shader_parses_and_validates` the shader.

![3D view with the depth cue on](3d-depth-cue.jpg)

The thin blue ring and fading lines centred on the map area in this and other headless captures
are the app's cold-start intro sweep (`ui::motion::intro`): it plays during the first 1.4 s after
launch and never again. Each headless capture is a fresh egui context whose clock starts at zero,
so every capture shows it; it is not part of the panes and is skipped under reduced motion.

## Real-time chunks

NEXRAD real-time chunk files, as the Unidata chunks bucket names them
(`YYYYMMDD-HHMMSS-NNN-S|I|E`: volume start, place in the volume, start/intermediate/end), open
like any other file: pick them, drop them, open their folder or a zip of them. Chunks from one
folder with one volume start become **one** source, joined in sequence order and read part by
part when shown; the file list shows it as `<folder>/<volume start> (N chunks)`. Its notes say
which chunks it was made from, which are missing (their sweeps are absent or cut short) and
whether the end chunk came. Without the start chunk (the volume header and the radar's identity)
the volume is one failure with that reason, not one per chunk.

| Check | Platform | Result |
| --- | --- | --- |
| Whole volume against NOAA's own file: KTLX volume 370, 2026-12-08 02:03:20Z, 55 chunks from `unidata-nexrad-level2-chunks`, and `KTLX20261208_020320_V06` from `unidata-nexrad-level2` | Linux container | **identical**: 3,618,442 bytes, SHA-256 `81812e89…d3466c75` both; 12 sweeps either way (`open_volume::tests::a_whole_chunk_volume_is_the_archive_file`, run with `HOOKECHO_CHUNKS_DIR`/`HOOKECHO_CHUNKS_ARCHIVE`) |
| Partial volume, committed fixture (start + 049–055, 168 KB) | Linux container | **opens**: one frame at 02:03:20Z, notes `chunks missing: 002–048`, only the upper tilts present; same result from paths and from shuffled dropped content (`real_time_chunks_open_as_one_volume_with_their_gaps_noted`) |
| No start chunk; a chunk given twice; bytes that are not a chunk under a chunk's name | Linux container | **refused** with the reason (`chunks_without_a_start_or_twice_over_are_refused`) |
| Browser drop and Windows folder of chunks | — | **not run** |

## Not established here

Windows desktop walkthrough (native picker and OS drag-and-drop), browser/WASM runtime (multi-file
picker builds; `cargo check --target wasm32-unknown-unknown` passes), Android (single-file SAF pick;
compile in CI only), and timing on real hardware.

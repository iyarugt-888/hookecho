# Storm-relative sections and time-height

Assignment 31. Base `623d1660` (on `feat/wsv3-redesign` `0a84fb83`).

![A section through the south storm, one column of its history restored, a storm not found in one scan, and the 3D cut linked to the section on a desk](section.jpg)

KTLX on 20 May 2013, public archive files, run through the app on a software GPU.

## In the app

- **Storm inspector**: pick a storm, then **Section along its motion**, **Across** or
  **Time-height**. Or draw a line: Tools, **Cross-section**, two taps on the map. The page's
  **Through a storm** menu has the same choices.
- Press or drag on the section: the mark on the map moves with it. Under it are the value, the
  beam's angle, its centre height and width, the time that radial was scanned, the distance from A
  and the height. Arrow keys work too. The mark and the line's ends can be dragged on the map.
- Where no beam passed there is hatching, and the reading says **Not measured** with the nearest
  beam. **Fill between beams** is an option and is off.
- The line goes with its storm from scan to scan. If the storm is not found, or may be another one,
  the line stays and the page says why.
- **Time-height**: a column a scan, for the storm or, with **Time-height here**, for the place under
  the cursor. Pressing a column shows that scan. "Not found", "not read" and "no scan" columns are
  hatched; a doubtful match has a dashed edge and a "?".
- **Ends, bearing and cursor** has the numbers. **Heights and drawing** has heights above the radar,
  the sea or the ground, the top, storm-relative velocity, **Cut the 3D view here** and CSV.
  **Reset** goes back to the line as first placed.
- Line, cursor, choices and storm are kept for the next start and in workspaces.

Before: a section filled the air between beams, stood still while the storm moved on, had no
time-height view, and its 3D switch did nothing while the 3D view showed the sweeps.

## Tests

- Unit: `columns` 3 in wxdata; `section_tool` 1, `section_window` 3.
- `gpu_section_through_a_storm_and_its_history`: every reading is compared with a gate looked up in
  the decoded sweeps by a separate calculation in the test: reflectivity at six places and
  velocity in one scan, then in four other scans, above sea level, and from a restored column.
- `gpu_section_drawn_by_hand_and_a_broken_track`: two taps, reset, a fixed place, a storm lost for
  one scan.
- `gpu_section_linked_to_the_3d_cut_on_a_desk`: 1440 × 900, the 3D cut and the section move each
  other.
- Beside them, passing: `gpu_storm_inspected…` (2), `gpu_strict_archive_keeps…`,
  `gpu_strict_linked_radars…`, `gpu_volume_cut…` (2), `gpu_a11y_every…` (2),
  `gpu_phone_station_at_every_shape`.
- Workspace: 3125 passed, 0 failed, 340 ignored (GPU and network). Clippy and the web build clean.

## Limits

- The solid 3D volume, and the small panel of the 3D cut, still interpolate between beams; only the
  section page keeps the gaps. The two can read slightly differently at one point.
- One radar at a time in the history. Each new scan or place must be read once.
- Heights above the ground need the terrain tiles; without them the page says so.
- Not run on a phone, a watch or in a browser; the pictures are the desktop build at those sizes.

## Files

New: `wxdata/src/columns.rs`, `app/section_tool.rs`, `app/section_window.rs`,
`app/section_tests.rs`. Changed: `app/xsection_edit.rs`, `ui/xsection_window.rs`,
`app/volume_inspect.rs`, `app/storm_inspector.rs`, `app/cell_core.rs`, `storm_scans.rs`,
`app/strict_playback.rs`, `app/floating_windows.rs`, `app/map_click.rs`, `app/palette_apply.rs`,
`app/workspace_apply.rs`, `app/construct.rs`, `app/mobile/mod.rs`, `settings.rs`, `app.rs`.

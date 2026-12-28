# Measured beam coverage and one probe in every view

Assignment 42. Base `d24c8272`.

![The cut with gaps kept, the cut's face standing in the 3D scene, the filled estimate, the section page, and the version without 3D textures](probe.jpg)

KTLX on 20 May 2013, public archive files, run through the app on a software GPU.

## In the app

3D view → **Cut and read**. Tap the cut, then **Pin**.

- While cutting, the solid volume, the cut's face in the scene, its small panel, the section page and the reading all
  show only what a beam measured. Between beams there is hatching or nothing.
- **Fill between beams (estimate)** turns the smooth picture on. Its label and hatching say so, and a reading there says
  "Not measured", the nearest beam, and "Drawn as about …: an estimate".
- A pin is one place and height. It stays while you turn the view, move the cut and step through scans. It gives the
  value, the beam's angle, height and width, when that radial was scanned, and the gate's number and azimuth. The last
  six scans' values are listed under it. **Cut through the pin** brings the cut to it. The section page has the same
  pin.
- Outside **Cut and read**, the 3D settings have **Only where a beam measured**; there it is off, as before.
- Heights are above the radar and above sea level. Above the ground is added only where terrain is loaded.
- A device without 3D textures gets the cut's face, panel, pin and readings; only the solid volume is missing.

| It says | It means |
|---|---|
| a value | The gate of the beam that passes there. A true zero shows as 0. |
| No echo, folded | A beam passed; it found nothing above its threshold, or could not tell the value. |
| Not measured: no beam here | Air between two beams. |
| … under the lowest / over the highest beam | Below the lowest tilt; or the cone of silence. |
| … missing from the scan | That tilt has no radial in this direction. |
| Not scanned | Past the radar's range. |
| Blocked by terrain | No echo, and terrain hides at least half the beam on the way. |

## Results

- `gpu_volume_one_gate_in_every_view`: one pin reads 17.7 dBZ from gate 81 of the 5.1° beam in the cut, after turning,
  on another cut and on the section page; 32.8 dBZ from the same gate in the next scan; 17.7 again on stepping back. A
  pin between beams, with the fill on and off, and one in the cone of silence are checked too.
- The same test compares the unfilled volume with the decoded gates. Of 404,455 coloured voxels, 404,382 hold their own
  gate's code. 73 hold the next gate's: they lie on the edge between two. 111,627 voxels are empty because no beam
  passed.
- `gpu_volume_probe_without_3d_textures`: the same pin, value and gate at 390 × 844.
- Unit: every way of not being measured, including a missing tilt and missing radials; a voxel is its beam's gate;
  terrain hiding a beam; a damaged saved pin.
- Beside them, passing: both older `gpu_volume_cut…` tests and the three `gpu_section…` tests.

| Release build, software GPU, 912 × 912 × 48 voxels | Filled | Measured only |
|---|---|---|
| 3D texture | 76.1 MiB | 76.1 MiB |
| Building it, off the interface thread | 211 ms | 344 ms |
| A frame | 135 ms | 135 ms |

The cut's face adds a 240 × 120 picture (0.1 MiB).

Workspace: 3170 passed, 1 failed, 365 ignored (GPU and network). The one that failed found a value just under zero
written as "-0.0"; it passes since that was put right. The whole set was not run again after. Clippy, the web build and
the Android library check exit 0.

## Limits

- The volume and sections do not draw terrain blocking; only the reading names it, and only with terrain loaded.
- A beam is drawn at least one voxel thick, so near the radar it looks thicker than it is. The reading uses its true
  width.
- Surfaces at one value (isosurfaces) and the separate 3D volume window still interpolate.
- One pin a pane, from that pane's radar. A volume of several radars is not made.
- While a loop plays or frames are slow the volume is drawn coarser, and says so. Readings are not affected.
- Not run on a phone or in a browser. Times on a real graphics chip will differ.

## Files

New: `app/probe.rs`. Changed: `wxdata/src/{columns,volume3d,xsection}.rs`, `loop3d.rs`, `view.rs`, `headless.rs`,
`app.rs`, `app/{volume_inspect,section_window,map_volume,view3d_state}.rs`, `ui/xsection_window.rs`, and the tests of
the cut and the section.

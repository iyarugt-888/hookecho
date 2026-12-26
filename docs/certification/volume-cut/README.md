# Cutting into the 3D volume

Base: `b8b86428`. Checked on the desktop build with the phone layout forced and software Vulkan, on the
Moore 2013 scans. **No phone or graphics card was used**, so times below compare builds, not devices.

## Where

3D map on (Station: menu button → cube) → **Cut and read** at the map's lower right, or the button in the 3D
view window. The pane shows the solid volume of its product, cut by an upright plane.

- Drag the round handle to move the cut; drag the rail beside the section to set the altitudes.
- Tap the cut, or drag on the section: value, height above the radar and above sea level, nearest beam and
  when that beam was scanned.
- **Views**: top, from S / W / N / E, face the cut. **Numbers**: altitudes, facing, offset, cursor. **Reset**.
- The card folds to the reading by its arrow, and by itself while the map is moved.
- Camera, altitudes and cut are kept per pane, across restarts and in saved workspaces.

![Before; the cut; a reading; a place no beam passed, altitudes cut; a device without solid volumes](cut.jpg)

A reading comes from the scan's gates, not from the drawn grid, and says which of these it is: a value, below
the radar's threshold (measured, no echo), range folded, or **not scanned**: no beam passed there.

## First picture

The scan on screen is built first from tilts prepared once, as a quick volume labelled "Preview · full detail
building", then replaced whole by the full one. Both carry the scan's identity: a preview is never shown for
another scan. Builds nobody waits for stop. Kept tilts: 128 MB at most (48 MB on Android and web).

Six KTLX scans a path, median ms (release build, `gpu_volume_inspect_paths`):

| Path | Cut | Something drawn, cold | All of it, cold | Warm |
|---|---|--:|--:|--:|
| Forward | off | 439 | 833 | 219 |
| Reverse | off | 364 | 755 | 164 |
| Scrub | off | 288 | 648 | 157 |
| Forward | on | 243 | 589 | 105 |
| Reverse | on | 191 | 542 | 111 |
| Scrub | on | 254 | 565 | 114 |

The last full volume shown is byte for byte the one a separate build gives. Peak memory 1.22 to 1.30 GB, of which
456 MB is the volume cache.

Strict playback, which shows no preview, against the base (`gpu_volume_throughput_smooth`, two runs of the base
around one of this): warm steps 249 / 227 / 228 ms against 202 to 271; cold 756 / 565 / 534 against 518 to 636. No scan
mixed, none blank. Runs differ by up to a fifth. In every run the upload part of a step was about 20 ms longer
here; there is still one upload a step into the same texture, and **the cause was not found**.

## Tests

`gpu_volume_cut_on_a_phone` and `gpu_volume_cut_without_3d_textures` drive the screens above; unit tests cover the
point reading (against the drawn section), a stopped build, preview identity, and saving.

Workspace gate: clippy with warnings denied 0 findings, web build check passed, 3069 tests passed, 0 failed, 318
ignored (they need a GPU, files or the network; the two above and the path timings were run by hand and pass).

Changed: `volume_inspect.rs` (new), `loop3d.rs`, `pane_upload.rs`, `view3d_state.rs`, `view.rs`, `settings.rs`,
`workspace.rs`, `wxdata/volume3d.rs`, `wxdata/xsection.rs`; small hooks in `app.rs`, `construct.rs`, `chips.rs`,
`floating_windows.rs`, `map_volume.rs`, `memory_trim.rs`, `pane_gpu.rs`, `pane_input.rs`, `strict_playback.rs`,
`workspace_apply.rs`. Archive download scheduling is untouched.

## Limits

- The full volume itself is not faster; only something useful comes sooner.
- While playing, the lighter loop volume is drawn, as before; readings stay full detail.
- The plane is upright. A slanted cut is not offered.
- Without 3D textures the tilts are drawn whole; the section and readings still work.

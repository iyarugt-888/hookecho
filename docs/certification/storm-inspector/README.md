# Storm inspector: one storm, scan by scan

Base: `a1476169`. Checked on the desktop build in the phone (390×844) and desktop layouts, software Vulkan, over
recorded KTLX scans of 2013-05-20 from a local server. **No phone was used.**

## Where

- Phone: the menu behind the logo → **Storm inspector** → **Pick on map**, then press a storm or a place.
- Desktop: **Analysis → Storm inspector**, or the palette. Also "Scan by scan" on a storm's card, "Scans" in the
  dock's inspector and "Inspect this storm" in the gate inspector.

Each scan is a row with its own time: strongest echo, velocity spread, lowest CC, highest ZDR and KDP. Press one and
the map goes to that scan and to where the storm was. Below are motion, trends, how high the beam was and what is
missing; then official warnings and experimental markers, each under its own heading. Up to eight storms are kept on
the device; **Compare** puts them side by side at one scan and **Back to live** leaves the replay.

![History; trends; a scan where it was not found; lost for good; compared](storms.jpg)

## How it behaves

- Scans already on the device are read. Others wait for "Download N more (about X MB)", one at a time, with Stop and
  Try again. Reach: 20, 40 or 90 minutes either side.
- Following uses the app's own cell finder and tracker; their thresholds are unchanged. A link is sure, unsure
  (dashed) or missing. Merges and splits are listed with **Show**; the other storm is never taken over by itself.
- After a loss it says "Lost after …", and that this does not mean the danger is over.
- A press outside every cell stays a fixed place, and offers "Follow the storm 9 km NNW" instead of guessing.
- A cell much wider than the measured 8 km circle is said to be so, with "Measure where I pressed instead".
- A dash is "not measured". A scan lacking a product names it.

## Tests

`gpu_storm_inspected_through_an_archived_event` (eight scans followed, a sample opened, a point outside a storm, a
one-scan gap, a loss, compare, back to live, kept for the next start) and `gpu_storm_inspected_on_a_desktop`, each in
its own process. `storm_scans` unit tests cover splits, merges, gaps and loss; `a_scan_without_a_product_says_which`
reads the first records of a real KPAH volume, which hold no velocity.

Workspace: clippy with warnings denied and the web check exit 0; 3089 passed, 0 failed, 328 ignored (they need a GPU
or the network). Of those, the two above, the archive replay and the accessibility walk were run and pass.

## Limits

- Cells are the 45 dBZ cores the app already finds; a storm whose core merges with a neighbour's is one cell.
- The maxima are from anywhere in the 8 km circle and column, not one point.
- Velocity is the scan's own, so strong folding can widen the spread.

New: `storm_scans.rs`, `app/storm_inspector.rs`, `app/storm_inspector_tests.rs`. Small edits: `app.rs`, `actions.rs`,
`construct.rs`, `floating_windows.rs`, `map_click.rs`, `palette_apply.rs`, `chrome/{mod,state}.rs`,
`chrome/dock/{cell,inspector,menus,mod}.rs`, `settings.rs`, `lib.rs`, `ui/{gate_inspector,workstation}.rs`,
`wxdata/celltrack.rs` (one function made public), `phone_{archive,rig}_tests.rs`.

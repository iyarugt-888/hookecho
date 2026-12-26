# The runs of a model

Base: `5d02908a` (the forecast comparison, on `a803e428`). It extends the two-run comparison of
[model-runs](../model-runs/README.md), whose pictures are the "before".

Checked on the desktop build with the phone layout forced and software Vulkan. **No phone was used.**

## Where

Station → **Models** → the run row under the model. ‹ › or a swipe along the row turns to the nearest
earlier or later run that can be shown; the strip under it has them all, oldest first, with what is really
published of each. "Hold the valid time" (on at first, kept) shows another run at the same clock time;
off, at the same lead.

**Pin … as reference**, then pick any run: the map shows the one minus the other. A tap on the map's own
strip, or **A / B**, turns between the two. A tap on the map reads both. **End comparison** puts the pane
back as it was before the pin.

![Stepped to 11Z; both runs read at a point; reopened with the reference gone; real HRRR runs](runs.jpg)

## What is published

The strip reads the provider's own directory listing and never the clock alone. On 2026-12-26 at 23:10 UTC
it said of the real HRRR: 21Z published to F+18h, **22Z published to F+8h of F+18h**.

| Source | How |
|---|---|
| HRRR, quarter-hourly HRRR, RAP, NAM, NBM, GFS, GEFS | Bucket listing, one request a run |
| ECMWF | Listing of its public mirror, which can be a little behind the portal |
| HiresW, RRFS, HREF, GDPS | No short listing: only the hour on the map is looked for |

Runs in sight and the next to step to are looked up, three at a time (four runs at most on mobile data).
A complete run is not asked about again, one still posting every two minutes. With the panel shut nothing is
asked. The next run each way is read ahead, one file at a time, off mobile data only.

Not subtracted: totals since a run's start, different grids, fields or valid times.

## Tests

Five rig tests (`gpu_runs_*`), each in its own process, with files made here: publication states, a failing
listing, swipe and buttons, a pin that outlasts later picks, reading, flipping, saving and reopening with the
reference answering 404, ending. `gpu_runs_strip_with_a_public_pair` does it with NOAA's own HRRR files
(7.1 MB for two runs, their listings and one read ahead). `run_inventory` checks the listings of all seven
listed sources against the real buckets, and that a run three days ahead is not out.

Workspace gate: clippy with warnings denied 0 findings, web build check passed, 3061 tests passed and one
failed, 315 ignored (they need a GPU, files or the network). The failure was the size limit on `app.rs`, one line
over; it was trimmed and that test and the rig tests above were run again and pass.

## Limits

- "Compare" now takes two swipes in the half-open sheet, where it took one.
- NAM: no files in its public bucket since 2026-11-03; every run reads "not out".
- A listing names files, not fields: a field missing from a published file still fails when read.
- The strip lists as many runs as the run menu; older ones come from the menu's "Archive run".

Fixed on the way: a tap by finger never pinned the layer probe (a lifted finger has no hover position).

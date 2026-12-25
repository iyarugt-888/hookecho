# Two runs of a model at one valid time

Base: `853b5c2c`, a descendant of `f12f5a78822d25b6d96e318d3fadb9c29f5af8ed` (`integration/station-watch`).

Everything here ran on the desktop build with the phone layout forced (`HOOKECHO_PHONE=1`), software
Vulkan, and model files made by the test itself (GRIB2 on the HRRR's own projection) in place of every
feed. **No phone was used, and no real model file was compared.**

## What it does

Before, a second run could only be seen by picking it, which moved the user's own choice, or in a second
pane. Now a pane holds two fixed runs at the same valid time and shows the one picked, the other, or the
first minus the second. The run, lead, product and pins in the controls are not touched, so "Back to 12Z"
and "Done" always return to the exact field picked. "Latest" is held to the run it meant at that moment.

![Map, panel, difference, other run](taps.jpg)

## Taps, from resting radar on a 390 × 844 screen

| Task | Taps |
|---|---|
| Open the model panel | 1 |
| Difference from the nearest earlier run, with a model field on the map | 2, and one swipe of the half-open sheet |
| Then the other run, the picked run, or the difference again | 1 each |
| A particular run instead of the nearest | +1 (open the list, choose) |
| Stop comparing | 1 |

At rest the bottom row has the same buttons in the same places before a model is shown, with one shown,
and with a comparison on the map and the panel shut. The row's clock and its second button follow the
forecast as they did before.

## When no difference is drawn

Nothing stands in for it: the map is empty, and the map and the panel both say why. "Back to" is beside it.

| Case | What it says |
|---|---|
| Snowfall, updraft helicity, and total precipitation (all but GFS and GEFS, whose moisture field is of the moment) | "This adds up from each run's own start, so the two cover different hours." Each run can still be seen |
| The other run ends too early, starts later, or has no step there | "The 13Z run ends at F+18h." (also in the list of runs, before choosing) |
| File missing or server failing | "10Z F+8h: not published (HTTP 404)." |
| Still loading | "Comparing 12Z and 11Z…" |
| The files disagree in source, field, level, valid time, run or grid | Refused after loading, by what the files' own stamps say |
| RTMA | An analysis has one run for each hour |

![Late, missing, past the end of a short cycle](unavailable.jpg)

Units are not carried in the data stamps. They agree because both sides are the same model's same GRIB
field through the same reader; a model changing its units between two runs would not be noticed.

## Panes

Three panes at once: one plain, two comparing with different runs. Each compared pane asked for its one
missing file and no other; ending one left the others as they were.

![Three panes](panes.jpg)

## Also fixed

A difference browsed from the file inventory was given the plain field's colours after the colour table
changed. Uploads now choose their scale in one place (`model_upload`).

## Files

New: `app/run_compare.rs` (rules, state, map strip, probe), `app/run_compare_tests.rs`. The panel is
`ui/model_panel.rs`. `ModelRequest` gained a `RunPair`, never fetched, so the changes in
`app/{model_context,overlay_poll,pane_gpu,pane_legends,layer_probe,models,palette_apply,capture_upload}.rs`,
`app/chrome/registry.rs` and `view.rs` are the places that must know a difference is not a field.
`dock/layers.rs` needed no change: it hosts the panel.

## Tests

```text
cargo test -p hookecho --lib run_compare
```

and one to a process, with `HOOKECHO_PHONE=1`, `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY` set to
`http://127.0.0.1:9`, and `NO_PROXY=127.0.0.1`:

```text
cargo test -p hookecho --lib gpu_runs_compare_in_a_few_taps -- --ignored
cargo test -p hookecho --lib gpu_runs_missing_or_late_are_said_and_nothing_stands_in -- --ignored
cargo test -p hookecho --lib gpu_runs_keep_to_their_cycle_their_steps_and_their_hours -- --ignored
cargo test -p hookecho --lib gpu_runs_compared_in_one_pane_leave_the_others_alone -- --ignored
```

The third covers a 48-hour cycle beside an 18-hour one, and 15-minute steps.

## Not verified

- Real model files, a real phone or GPU, and TalkBack.
- Models other than the HRRR and its 15-minute product were checked by rule only, not by comparing files.
- Browsed inventory fields are not covered; they keep their own difference picker.
- A comparison is not saved with a workspace, and the desktop panel was not looked at on screen.

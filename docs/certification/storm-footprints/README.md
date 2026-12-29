# Storm outlines, splits and arrival ranges

Assignment 43. Base `2d8ac742`.

![The measured outline and where it may go; an earlier outline; a core that split; a place's distance over time](phone.jpg)

KTLX on 20 May 2013, public archive files, run through the app on a software GPU.

## In the app

The menu behind the logo → **Storm inspector** (desktop: **Analysis**).

- The picked storm has its outline on the map: every gate of 45 dBZ or more that touches the next, on the lowest tilt. A
  full line is the edge as measured. Dots are where the ground beyond was not measured. Gaps in it stay gaps.
- **Places** gives each place's distance from the measured edge, when the edge was nearest, and when it could arrive.
- Dashed lines are how far it may reach in the next hour and where it would lie at the end of it.
- **Outline of …** has the threshold, tilt, radar, scan times, size, gaps and share not measured. The marks under it are
  the scans: press one to see that outline over the scan shown.
- Where a storm splits into cores of like size the page asks which it is, with A and B on the map. Until you say, the
  one nearest where it was heading goes on, without an estimate.
- If the storm is plainly in another core than the one the middles lead to, the track stops there and says so.

An estimate is withheld, with the reason, for all that withheld it before, and now also for: a split or merger into like
cores, or a core away from where it was heading, until three scans later; a turn of more than 45° within the last six
scans; 30% or more of the edge not measured; a CC below 0.8; an outline not read yet.

The range is what many motions of the measured shape give: the spread of the track as before, and the motion over each
shorter run of the last scans. The page says it is no chance of anything. Warnings are listed apart, as before.

## Outlines against circles

`outlines_against_circles_over_a_recorded_event` takes each storm at each scan, estimates the next hour (or as long as
it was followed, 15 minutes at least) for places 6 km apart, and looks at where its core then went. The circle has the
core's area and the old rules.

| | Moore, KTLX, 20 May 2013 | Derecho, KDMX, 10 Aug 2020 |
|---|---|---|
| Kind | separate supercells | a line, with merging cores |
| Scans | 9, 19:46 to 20:20 UTC | 18, 15:01 to 16:58 UTC |
| Storms followed long enough | 35 | 74 |
| Estimates by both | 10 | 24 |
| Places the core reached | 87 | 226 |

| | Moore: circle | outline | Derecho: circle | outline |
|---|---|---|---|---|
| "Could reach it": did not come | 40 of 103 (39%) | 56 of 126 (44%) | 118 of 263 (45%) | 190 of 361 (53%) |
| Came, not said | 24 (28%) | **17 (20%)** | 81 (36%) | **55 (24%)** |
| Came within the range of times | 52% | **87%** | 43% | **70%** |
| Width of the range, median | 7.4 min | 7.4 min | 11.7 min | 14.0 min |
| Plain motion, time off, median | 3.0 min | **1.0 min** | 3.9 min | **2.7 min** |
| … 9 in 10 within | 8.3 min | **4.2 min** | 9.8 min | 10.2 min |
| Withheld | 24 | 25 | 49 | 50 |

So the outlines miss less and are nearer in time, and **say "could reach it" more often in vain**. In each event the
circle still gave one estimate where the outline gives none.

Most were withheld for having been seen in fewer than three scans (Moore 18, derecho 38).

These are two events and few estimates. The limits (15%, half, 30%, CC 0.8, 45°) were set while looking at both, so they
are no measure of how it does elsewhere. **Kept for that, and not opened:** KBMX, 27 April 2011, 20:01 to 22:55 UTC,
from the same public archive. To run it: `HOOKECHO_EVENT_DIR=<folder> cargo test --release -p hookecho --lib
outlines_against -- --ignored --nocapture`.

### Rerun, 29 December 2026

The same two events, still development data, gave the same figures. The rule was not changed: asking for more of the
motions to agree lowers false impacts only by missing more, and both events say so.

| Motions that must reach a place | Moore: false, missed | Derecho: false, missed |
|---|---|---|
| any | 49%, 8% | 58%, 11% |
| **a quarter, or the plain one (the app)** | **44%, 20%** | **53%, 24%** |
| half | 19%, 32% | 26%, 45% |
| every one | 0%, 64% | 11%, 75% |

What changed is what is said, as one phrase stood for quite different odds:

| Told now | Moore: came | Derecho: came |
|---|---|---|
| "Every motion tried takes its core there" | 35 of 42 (83%) | 69 of 88 (78%) |
| "Could reach it ..., or miss" | 35 of 84 (42%) | 102 of 273 (37%) |
| "... a few of the motions tried reach it" | 10 of 459 (2%) | 42 of 864 (5%) |
| No motion reaches it | 7 of 4301 | 9 of 10900 |

The third row held most of the misses (10 of 17 and 42 of 55), and a shared summary called it "Would pass it by". The
page now gives the false and missed shares together under **What this assumes**. A place is counted for as long as its
storm was followed, so the third row's reach may come later than anything here could see. Storms followed under 15
minutes (132 and 401 picks) are in no figure.

Two faults in following a storm over time were found by reading and are fixed, each with a test that failed before:

- Scans read later could show that a storm's track had run into another core. The path stopped there, but the kept
  history went on with the other core's scans, and an estimate could rest on them.
- Where the user had gone on with another storm after a split, and the scan of that choice was no longer in memory, the
  first storm's track wrote over the chosen one's.

KBMX was not opened.

Cost, release build: outlines take a scan from about 4 to 5 ms to 12 to 26 ms on the derecho, off the interface thread,
and up to 0.2 MB a scan in memory.

## Tests

- `gpu_impact_outlines_past_and_split`: the edge's distance beside one worked out from the decoded gates another way; an
  earlier outline; a finger scrolling over the marks; a real split, asked about and chosen.
- Passing beside it: `gpu_impact_on_a_phone…`, `gpu_impact_on_a_desktop`, both `gpu_storm_inspected…`,
  `gpu_section_through_a_storm_and_its_history`.
- Unit: the outline is the gates' own edge; gaps; north; missing radials, folded gates and the end of the reach; a
  narrow core that hits where its circle would miss; halves, a chip, a neighbour taking over, a merger; every reason.

Workspace: 3183 passed, 0 failed, 367 ignored. Clippy, the web check and the Android library check exit 0. In the full
check run the on-screen tests were not repeated together; each passed alone.

## Limits

- One threshold and one tilt, the lowest. Outlines are not kept between starts: scans on the device are read again.
- The projected shape is the measured one. Storms grow, shrink and bend; on a line that is most of the error left.
- "Came" is the same storm's core by this app's own following. Another core reaching the place does not count.
- CC tells weather from clutter for the whole core, not gate by gate. Radars without it are not checked.
- Not run on a phone or in a browser.

New: `wxdata/src/footprint.rs`, `storm_impact_eval.rs` (test only). Changed: `wxdata/src/{celltrack,lib}.rs`,
`storm_impact.rs`, `storm_scans.rs`, `lib.rs`, `app/{storm_impact_ui,storm_inspector,storm_impact_tests}.rs`.

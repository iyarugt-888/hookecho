# Linked radar, section and smooth-volume playback: where the time goes

Assignment 16. Base `aec36628`, which holds assignment 10 (`0c72a17c`).
Measured 2026-12-25 on one Linux machine: 4 cores, no GPU (llvmpipe, so drawing is on the same
cores), the twelve Moore volumes of 2013-05-20, decoded before the clock starts.
Release optimisation, but `lto=off, codegen-units=16`: the shipping link takes over ten minutes
here. Both sides were built the same way.

## The slowest stage

Milliseconds of preparation for one complete set of linked radars, before:

| Stage | ms a set |
| --- | ---: |
| Sorting the radials of every tilt into bins, for the grid | 43-50 |
| The section, nearly all of it the same binning again | 46-56 |
| Filling the 3D grid | 32-46 |

One scan was binned twice, a tilt at a time on one core. Now a scan's tilts are binned side by
side, and the section and the grid share them: 17-29 ms for both. The same function serves
the smooth volume.

Drawing takes more in total (about 200 ms a set), but that is the software renderer repainting while it
waits for the set. It fell to about 110 ms without being touched, because the wait is shorter.

## Before and after

Each path visits six scans and waits at each for the whole set. Cold: no smooth volume built. Warm:
three more laps. A range is every run of every path (forward, reverse, scrub), two runs before
and three after.

| Complete sets a second | Before | After |
| --- | ---: | ---: |
| Linked radars, section and 3D | 3.7 - 4.5 | **5.7 - 8.1** |
| With the smooth volume, warm | 3.7 - 4.0 | **4.7 - 5.5** |
| With the smooth volume, cold | 1.5 - 1.9 | 1.6 - 2.1, no clear change |

| p95 of one set, ms | Before | After |
| --- | ---: | ---: |
| Linked | 264 - 322 | 149 - 197 |
| Smooth, warm | 280 - 324 | 205 - 266 |
| Smooth, cold | 572 - 745 | 511 - 762 |

| | Before | After |
| --- | ---: | ---: |
| Missing scans; mixed passes; blank map, section, 3D or smooth passes | 0 in all | 0 in all |
| Peak memory, linked | 820 - 833 MiB | 816 - 820 MiB (see note) |
| Peak memory, smooth | 1205 - 1256 MiB | 1201 - 1258 MiB |
| Smooth volumes kept | 479,102,304 bytes | the same |

Note: `after1` and `after2` read 932-950 MiB for linked radars because a check of the binned data ran first in
the same process. It has its own test now; `after0` is the same product code without it.

A scan counts once, when the map changes to it. Repeated passes are not counted.

## Playback at 4 scans a second

`scripts/certification/playback.py --smooth`, 15-20 s each, one run a side. All consistent.

| Scan changes a second (pass p95) | Before | After |
| --- | ---: | ---: |
| One radar | 3.33 (65 ms) | 3.46 (85 ms) |
| Linked | 3.27 (71 ms) | 3.53 (77 ms) |
| Smooth volume | 3.25 (90 ms) | 3.74 (122 ms) |

Closer to the 4 asked for, not there. Single passes got slower at p95, likely because more
sets are being prepared beside the drawing on the same four cores.

`gpu_strict_playback_survives_scrubs_gaps_and_changes` was run by itself and passes: 30 fast scrubs,
a cancelled build, a missing scan, a product change and a radar change.

## The picture is the same

No resolution, field or limit changed. The binned tilts are compared, whole, with each tilt
binned alone: on the committed file, and on Moore for reflectivity, velocity and dealiased velocity.

## Tried and dropped

Filling the smooth volume's cells is now its slowest part (about 240 of 380 ms). A shorter search
up each column gave the same cells and no measurable gain, so it is not here.

## Commands

    export HOOKECHO_MOORE_DIR=<dir> HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9
    export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
    cargo test --release -p hookecho --lib gpu_volume_throughput_linked -- --ignored --nocapture
    cargo test --release -p hookecho --lib gpu_volume_throughput_smooth -- --ignored --nocapture
    cargo test --release -p hookecho --lib moore_tilts_binned_together -- --ignored
    cargo test --release -p hookecho --lib tilts_binned_together
    cargo test --release -p hookecho --lib gpu_strict_playback_survives_scrubs_gaps_and_changes -- --ignored
    python3 scripts/certification/playback.py target/linked-playback --smooth

"Before" is the base with only the stage timers and this test added. All figures: [raw.json](raw.json).

## Not verified

A physical GPU, Windows, a phone, and the shipping link settings. With a real GPU drawing is not on these cores,
so the share of each stage will differ. The browser has no threads: it gains only the shared binning. No competitor was measured.

## Files

`wxdata/src/level2.rs`, `hookecho/src/{view,loop3d,stage_clock}.rs`,
`hookecho/src/app/{strict_playback,view3d_state}.rs`; tests in `app/volume_throughput_tests.rs`, `app/linked_playback_tests.rs`.

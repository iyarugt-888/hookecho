# Repeated archive steps on a slow link

Base `38c55567`. Measured 2026-12-25 and 26: 4 × Xeon at 2.1 GHz, no GPU (llvmpipe through Vulkan), the
public Level II bucket through a relay held to 2500 kB/s. Two linked radars in strict mode, KTLX and
KINX, 2013-05-20. Median of 3 (range).

**Five steps, 1.5 s apart, now reach the full two-radar picture about a quarter sooner,** with a
little less traffic. This is quicker than before the slowdown that `strict-archive` recorded.

| Sum over five steps, ms | Before | After | MB, before / after |
| --- | --- | --- | --- |
| Back | 30,031 (29,644-30,877) | **22,613** (20,589-23,515) | 125.8 / 118.4 |
| Forward | 30,110 (28,867-31,609) | **23,900** (21,112-25,162) | 140.6 / 134.7 |

## Where the time went

Each scan has its own record of when it was started, received, decoded and painted.

| Five steps, ms | Back, before | Back, after | Forward, before | Forward, after |
| --- | --- | --- | --- | --- |
| Until the first radar's scan is in | 7,041 | 19,287 | 10,349 | 20,926 |
| **Then waiting for the other radar's scan** | **21,646** | **1,003** | **18,167** | **795** |
| Then decoding | 944 | 955 | 839 | 895 |
| Then building and presenting | 1,070 | 848 | 1,121 | 1,078 |

Two background downloads may run on a slow link. The first pane took both, for its next scan and the one
after, so the other radar's next scan never got a head start. Nothing is shown in strict mode until both
are in.

To tell this from the lower limit alone, three versions ran side by side (five steps back, 3 rounds):

| | Full set, ms | MB |
| --- | --- | --- |
| Two slots, first pane first (before) | 30,537 (29,404-30,538) | 129.6 |
| Four slots, the limit before `strict-archive` | 25,775 (25,223-26,180) | 119.2 |
| **Two slots, panes take turns (kept)** | **23,218** (20,845-23,251) | 120.1 |

## The change

In a strict linked set, a pane loads its scan after next only when no pane still lacks its next one. Only
the choice of the next background download changed, in `archive_loads.rs`. Selected scans, dropping
passed downloads, the number of slots, both caches and the rules for phones and browsers are as they were.

**The cost:** the first radar's scan alone is in memory later. Strict mode never shows it alone. Panes that
are not strictly linked keep the old order.

| Other paths, ms | Before | After | MB, before / after |
| --- | --- | --- | --- |
| Cold jump | 6,206 (6,163-6,344) | 6,128 (6,045-6,463) | 68.9 / 69.0 |
| 12 forward, 80 ms each | 10,075 (9,767-11,758) | 9,987 (9,676-11,738) | 82.6 / 82.6 |
| 8 forward, 5 back | 8,370 (8,335-9,572) | 8,440 (8,401-9,647) | 59.5 / 59.9 |
| Open link: cold jump | 857 (843-985) | 993 (959-1,067) | 78.3 / 74.1 |
| Open link: 12 forward | 1,134 (1,116-1,165) | 1,215 (1,064-1,735) | 83.1 / 81.6 |
| Open link: 8 forward, 5 back | 1,101 (1,034-1,196) | 1,072 (976-1,083) | 72.2 / 76.5 |
| Open link: 5 back | 989 (984-994) | 991 (981-1,164) | 138.5 / 139.1 |
| Open link: 5 forward | 1,179 (1,116-1,205) | 998 (923-1,145) | 157.3 / 165.4 |

All of these ranges overlap. Three rounds could not show a small difference.

**How it was run.** Both versions ran at the same time, each behind its own relay, with memory and disk
caches emptied before every round. Other test work ran on the machine during part of it. The build was a
release build without link-time optimization. Everything recorded, scan by scan: [raw.json](raw.json).

## Files

`app/archive_loads.rs`, `app/archive_fetch.rs` and their tests; `app/strict_archive_tests.rs` (the
per-scan record). The record is compiled into tests only.

## Commands

```text
cargo test -p hookecho --lib archive_loads                                       # 22 pass
# each alone, with HOOKECHO_MOORE_DIR set and the three proxy variables at http://127.0.0.1:9
cargo test --release -p hookecho --lib <name> -- --ignored --nocapture
  gpu_strict_archive_scrub_leaves_nothing_on_the_link                            # pass
  gpu_strict_archive_keeps_linked_radars_together                                # pass
  gpu_strict_archive_playback_passes_a_scan_that_never_comes                     # pass
# timings; HOOKECHO_ONLY picks one path, and the record goes to target/linked-playback
HOOKECHO_ARCHIVE_TIMING=1 HOOKECHO_LINK_KBPS=2500 HOOKECHO_REPS=3 HOOKECHO_ONLY="steps back" \
  cargo test --release -p hookecho --lib gpu_strict_archive_timings -- --ignored --nocapture
```

## Not claimed

- Any time on a phone, a metered link or a real GPU. The phone rules were not changed or timed.
- More than two linked radars, or other link speeds between 2500 kB/s and an open one.
- Anything about Nuxrad.

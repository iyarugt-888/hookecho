# Strict linked playback over scans that still have to be loaded

Base `19c9f48f`, which already holds both archive demand loading and strict linked playback.
Measured 2026-12-24 on Linux: 4 cores, no GPU (llvmpipe through Vulkan), the public Level II bucket
over the container's own network. Two linked radars, KTLX and KINX, 2013-05-20.

## What was wrong

| Found on the base | Now |
| --- | --- |
| Strict mode loaded its scans as background work that nothing could drop. A scrub left up to 5 passed downloads on the link beside the selected one | They belong to the set being prepared and go when it goes: at most 2 left |
| The demand loader and the strict set could each start and retry the same selected scan | The demand loader owns a selected scan; the set waits for it |
| A scan on screen in one pane was not found by the set that needed it, which then waited for a load nobody would start | The set takes the scan the pane is showing |
| A step taken before the panes were aligned (a loop export does this) prepared a set of the new scan and the old partner | Panes are aligned first, so no half set is prepared |
| On a slow link up to 4 neighbours shared the bandwidth | 2, until a volume has arrived within 300 ms |

The order did not change: the selected scan never waits for a neighbour. On a link that has just
delivered a volume within 300 ms, neighbours now load beside it. If the selected scan then takes
longer than 300 ms, they are dropped and it has the link alone. Phones and browsers never do this,
because a fast link there can be a metered one.

## Timings

Median of 3 (min-max), ms from the last move of the playhead. "Decoded" is the selected scan;
"set" is both radars painted together. MB is everything received. Caches are emptied before each
run. At 2500 kB/s the two builds ran at the same time, each behind its own limited relay.

2500 kB/s:

| | Decoded, base | Decoded, now | Set, base | Set, now | MB, base / now |
| --- | --- | --- | --- | --- | --- |
| Cold jump | 8269 (7575-8319) | **5982** (5962-6093) | 8319 | **5982** | 77.2 / 71.2 |
| 12 forward, 80 ms each | 17974 (17491-19494) | **9823** (9716-10885) | 17974 | **9823** | 104.3 / 83.2 |
| 8 forward, 5 back | 16460 (15390-16899) | **8257** (8110-8325) | 16460 | **8325** | 71.4 / 60.8 |
| 5 steps back, 1.5 s each, total | 9736 (8676-10114) | 8290 (6410-11637) | 26493 (25810-26658) | **29528, slower** (28614-30723) | 130.5 / 131.5 |
| 5 steps forward, 1.5 s each, total | 17610 (15347-18322) | 14280 (12067-14674) | 29009 (27280-29210) | **31099, slower** (30660-31553) | 149.1 / 146.9 |

Open link, two rounds each:

| | Set, base | Set, now | MB, base / now |
| --- | --- | --- | --- |
| Cold jump | 794, 783 | 713, 714 | 72.7 / 67-75 |
| 12 forward | 998, 1040 | 1054, 1094 | 116 / 81 |
| 8 forward, 5 back | 856, 999 | 951, 950 | 94 / 65 |
| 5 steps back, total | 1304, 1285 | **795, 884** | 135 / 135-137 |
| 5 steps forward, total | 1278, 1278 | **863, 893** | 169 / 168 |

**Known cost.** Stepping slowly on a slow link, the scan you selected comes sooner but the whole
two-radar set comes 7 to 11 percent later. The ranges do not overlap, so it is unlikely to be
chance. The probable cause is loading 2 neighbours instead of 4; that was not tested on its own. The gain on jumps and scrubs is far larger, so the limit
stays.

Since found and fixed: [archive-stepping](../archive-stepping/README.md).

On the open link, the scrubs differ by less than the runs do between themselves, with about 30
percent less traffic. A plain (not strict) pane, 5 runs twice round: one jump 508, 508 ms before and
503, 486 now; 12 forward 857, 855 before and 917, 847 now. That is within the spread. The jump downloads
more: 34.2 MB before, 42.2 and 39.3 now, because neighbours start beside it.

Everything printed: [timings.txt](timings.txt). An earlier version of the timing test left decoded
scans in the panes, which made "cold" jumps after the first warm. Its numbers were thrown away.

## The cases asked for

| Case | Test | Result |
| --- | --- | --- |
| Selected scan missing | `gpu_strict_archive_scrub_leaves_nothing_on_the_link` | the last whole set stays up and says why; the scan is always on the link |
| Cached neighbours | same | a scan on disk shows at once, whatever is still missing |
| Rapid reversal | same | what was passed comes off the link |
| Return to live | same | nothing left loading, no set held |
| Two radars | `gpu_strict_archive_keeps_linked_radars_together` | both or neither, never one |
| Active strict worker, playback | `gpu_strict_archive_playback_passes_a_scan_that_never_comes` | passed over within its bound; later scans are not held up |

The first three run against a link that takes connections and never answers, so whatever is asked
for stays asked for until something drops it.

## Commands

```text
cargo test -p hookecho --lib archive_loads
HOOKECHO_MOORE_DIR=<dir> cargo test --release -p hookecho --lib <one gpu_strict_archive test> -- --ignored --nocapture
HOOKECHO_MOORE_DIR=<dir> HOOKECHO_ARCHIVE_TIMING=1 HOOKECHO_LINK_KBPS=2500 HOOKECHO_REPS=3 \
  cargo test --release -p hookecho --lib gpu_strict_archive_timings -- --ignored --nocapture
HOOKECHO_ARCHIVE_TIMING=1 HOOKECHO_LINK_KBPS=0 HOOKECHO_REPS=5 \
  cargo test --release -p hookecho --lib archive_selection_timings -- --ignored --nocapture
```

The base was timed with the same test files copied into a checkout of it.

## Not claimed

- No physical GPU was here. Painting is on the CPU, so times to the painted set are not a desktop's.
- The bucket was reachable. How the timing test behaves without it was not measured; the other
  three tests need no network.
- The container's link is a data centre's. "Open" is not a home connection, and nothing here
  measures a lossy or a mobile one. The 300 ms limit and the 2 slots were chosen on these two links.
- Other programs on this machine and the bucket's own load vary, and 3 runs are few.

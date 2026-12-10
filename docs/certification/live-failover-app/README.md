# Running-app failover, recovery and archive hold — Linux

Test: `app::data_poll::live_failover_tests::app_primary_cut_mid_volume_falls_back_recovers_and_respects_archive`
(ignored; run alone in its own process). Platform: Linux container, llvmpipe (Vulkan, CPU),
debug build. Recorded at the commit that adds this file. Windows, browser/WASM and physical
Android were not run.

```
HOOKECHO_APP_FAULT_CONTROL=1 HOOKECHO_MOORE_DIR=<dir with KTLX20130520_*_V06.gz> \
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 \
NO_PROXY=127.0.0.1 \
cargo test -p hookecho --lib app_primary_cut_mid_volume -- --include-ignored
```

## What is real and what is scripted

| Part | Here |
| --- | --- |
| App constructor, frame-time `manage_stream_at` → `sync_radar_providers` → `spawn_stream`, message channel, `LiveScan`, GPU upload | real |
| Dual-feed health monitor, failover manager, arbiter, delivery-failure accounting | real |
| Completed-volume fallback | real `NoaaTgftpLevel2Provider`: HTTP `dir.list` and volume fetch from a loopback mirror, Archive II decode, end-of-scan admission |
| Data | three consecutive real KTLX volumes, 20 May 2013 (20:03:56, 20:08:11, 20:12:29 UTC) |
| Primary chunk feed | **scripted**: the `nexrad-data` S3 client cannot be pointed at a loopback server. It publishes the real volumes sweep by sweep, through the same merge the live stream uses, and fails every subscription while cut |
| Source clock | **set** to the hour the volumes were live (`radar_provider_manager::test_seam::NOW`) |
| Monotonic clock for retries | the test advances it 5 s per pass while cut, to skip the 60 s retry wait |

The real NOAA TGFTP host was not reachable from the build container, so a live independent
upstream was not observed. An earlier record ([live-fallback](../live-fallback/README.md)) fetched
from it on Windows.

## Sequence and result

| Step | Observed |
| --- | --- |
| 1. Primary publishes N+1, sweeps 1–4 | pane 0 shows `…200811_V06-04`, revision 4, provider Unidata |
| 2. Primary cut mid-volume | three lost subscriptions (`delivery_failures [3,0,0]`), reason "transport error"; 131 s on the app's clock, 1.0 s real; source mode "completed volumes only" |
| Fallback offers only N (older) | refused; pane stays on N+1 sweep 4, revision unchanged |
| Mirror lists N+1 complete | TGFTP delivers all 17 sweeps of N+1 |
| 3. Primary returns with N+2 | arbiter returns to the primary after advancing observations, reason "preferred source recovered", 3.4 s real; progressive radials again |
| 4. Analyst selects archive N on pane 0 | two more primary sweeps arrive; pane stays on N, revision unchanged, frame hash identical |
| Sibling pane held on N throughout | frame hash identical at start and end |

![Frames](failover-frames.jpg)

## Latency, kept apart

Per accepted progressive revision (µs from the scripted primary's receipt mark). The fallback
revision has no transport receipt, so it has no rows; it is not given a zero.

| Revision | → accept | → queue writes | → GPU completion callback |
| --- | --- | --- | --- |
| N+1 sweep 1 | 96 684 | 127 539 | 135 345 |
| N+1 sweep 2 | 69 161 | 94 599 | 98 869 |
| N+1 sweep 3 | 86 989 | 100 824 | 105 143 |
| N+1 sweep 4 | 120 300 | 136 339 | 141 422 |
| N+2 sweep 3 | 254 640 | 277 413 | 283 586 |

- Receipt → accept includes the test's 40 ms pump cadence, not the app's frame loop.
- The GPU callback is registered on the pane's next repaint, which the test issues straight away
  as the app does; a later registration is recorded as "too late", never as a time.
Re-run with the next-frame stage (`receipt_to_present_returned_us`), same platform, same build
kind:

| Revision | → accept | → queue writes | → next frame of the pane prepared | → GPU completion callback |
| --- | --- | --- | --- | --- |
| N+1 sweep 1 | 106 405 | 139 061 | 141 187 | 150 153 |
| N+1 sweep 2 | 90 060 | 116 589 | 117 677 | 122 602 |
| N+1 sweep 3 | 109 449 | 128 455 | 130 066 | 135 169 |
| N+1 sweep 4 | 83 319 | 98 075 | 99 159 | 102 726 |
| N+2 sweep 3 | 188 566 | 206 696 | 207 778 | 212 060 |

- The next-frame stage is stamped when the pane prepares its next frame. In a window, eframe does
  that only after the swap-chain `present()` for the drawing frame has returned, so there it is an
  upper bound on "present returned". This harness has no window and no present call, so here it
  bounds only the next frame. It reads before the GPU callback because the device reports
  completion at a later poll. The test asserts it never precedes the queue writes it bounds.
- **Visible presentation is not observed**: no window, compositor or display. Each row carries
  "no compositor or external display observer attached". L4 (presentation distributions) stays open.

Raw records: [`observations.json`](observations.json); with the next-frame stage, [`observations-next-frame.json`](observations-next-frame.json).

## Against the real NWS mirror (live independent upstream)

`app::data_poll::live_failover_tests::app_primary_cut_falls_back_to_the_real_tgftp_mirror_and_follows_it`
runs the same failover with the real TGFTP mirror (`tgftp.nws.noaa.gov`) as the fallback, over
the real network. The volumes are real current KTLX scans. The primary chunk feed is still
scripted, but it publishes real volume N's own sweeps. The source clock is held only until the
cut is served; after that it is off.

Run on 2026-12-10 (Linux container, llvmpipe) at `b488bad8` plus the docs commit:

| Step | Result |
|---|---|
| Seeded from the mirror | `KTLX_20261210_091337.bz2`, 12 sweeps |
| Primary mid-volume | `KTLX20261210_092021_V06`, 4 sweeps, then cut |
| Mirror after the cut | `KTLX_20261210_092021.bz2` complete (12 sweeps) on screen **3.1 s** after the cut; reason "stale source data"; mode "completed volumes only" |
| Next real volume, clock seam off | `KTLX_20261210_092714.bz2` through the mirror alone, **333 s** later (09:34:16Z) |

Command, with the container's own proxy (not the deny-all one the loopback test uses):

```
HOOKECHO_LIVE_UPSTREAM=1 cargo test -p hookecho --lib \
  app_primary_cut_falls_back_to_the_real_tgftp_mirror_and_follows_it -- --include-ignored
```

Observations: [observations-live-tgftp.json](observations-live-tgftp.json).

- An earlier run the same morning failed: volume N never reached the pane after the cut. The
  likely cause is that the test took a file the mirror was still writing. That file decoded,
  but with fewer sweeps than its VCP. The test now uses only whole volumes (sweeps ≥ VCP cuts).
  The next two runs passed: 09:16–09:27Z (8.3 s to fallback, 368 s to the next volume) and the
  run in the table.
- Still scripted or unobserved:
  - recovery back to a *real* primary chunk feed;
  - the primary's S3 client, which cannot be pointed at a fault injector;
  - scan-out.

## Both upstreams real, real clock

`app::data_poll::live_failover_tests::app_real_primary_cut_mid_volume_falls_back_to_real_mirror_and_recovers`
uses both real feeds over the network:

- **Primary:** the real Unidata Level II chunk feed on AWS S3. It sits behind a switch that
  ends its subscriptions with an injected connection reset, at the provider boundary the app
  calls. Nothing else about the feed is changed.
- **Fallback:** the real NWS TGFTP mirror.

The real clock is used throughout; there is no clock seam.

Run on 2026-12-10, 09:38–09:42Z (Linux container, llvmpipe) at `17c22802`:

| Step | Result |
|---|---|
| Seeded | `KTLX20261210_092714_V06`, from the primary's own archive path |
| Real primary streaming | chunk `20261210-093403-036-I` of the 09:34:03Z volume, mid-volume |
| Cut → mirror selected | **114.7 s** after the cut, after 3 delivery failures; reason "transport error"; mode "completed volumes only" |
| On the mirror | the pane keeps the primary's newer partial volume: the mirror's newest whole volume (09:27:14Z) is older and is not shown |
| Cut lifted → primary back | **23.2 s** later; reason "preferred source recovered" |

Observations: [observations-live-both.json](observations-live-both.json).

**Finding (fixed in `02a3b302`):** on the real clock, switching to the fallback took about
two minutes. The monitor needs three lost subscriptions, and each retry waited 60 s. The
loopback test advances a virtual clock 5 s per pass, which skips those waits, so it never
showed this.

**Fix:** the first two retries of a loss streak now come after 5 s and then 15 s; from the
third on, the wait is 60 s again. An advancing delivery, a pause or a change of source resets
the streak. Covered by `app::live_session::tests::a_loss_streak_retries_at_5_then_15_then_60_seconds_and_resets`.

Rerun at `02a3b302`, 2026-12-10, 10:00–10:03Z:

| Step | Before (`17c22802`) | After (`02a3b302`) |
|---|---|---|
| Cut → mirror selected | 114.7 s | **16.1 s** (3 delivery failures, "transport error") |
| Cut lifted → primary back | 23.2 s | 40.5 s ("preferred source recovered") |

Observations: [before](observations-live-both.json), [after](observations-live-both-staged.json).
Recovery time depends on when the primary's monitor next sees advancing data, so it varies
with the radar's chunk cadence. One run each is not a distribution.

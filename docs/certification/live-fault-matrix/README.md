# Live sources under fault, and measured live latency

Base: `19c9f48f70a0bd40e0ac4aa4e16d5a172206f17b` (`integration/station-watch`). Roadmap: live radar
L2, L3, L4.

## Result

- **L2 done in the app loop.** Eight faults run in one session against a scripted primary and a
  local mirror. One failed before this change and is fixed.
- **L3 done up to GPU completion.** Each accepted revision now carries first byte, whole body,
  decode, acceptance and GPU completion.
- **L4 is partial.** 1,013 real observations have p50/p95/p99 up to GPU completion on a software
  GPU. **Visible presentation has zero samples**: there was no window, compositor or display.
  Measured since on an X11 screen: [live-presentation](../live-presentation/README.md).

## Defect: the fallback could not finish an interrupted volume

The app refuses an update older than the one shown. The primary dates an update by when its chunk
was uploaded, near its *end*. The TGFTP mirror and the completed-volume poll dated theirs by the
volume's *start*. So after the primary died mid-volume, the mirror's complete copy of the same
volume looked older than the partial one and was refused. The pane kept the partial volume until
the next one was published.

Before, on the base code:

```
the completed volume was never shown: the pane keeps 20130520-200811-007-I with 6 of 17 sweeps
```

After: `"step": "mirror completed the interrupted volume", "sweeps": 17`.

Both fallback paths now compare the newest radial in the volume (`wxdata::live::newest_radial_clock`,
which ignores clocks outside the volume's possible span). The time shown to people for a polled
volume is unchanged. The browser takes the same path.

Two smaller faults in the timing record are also fixed:

- When S3's `Last-Modified` could not be read, an update was dated "now". It is now dated by its
  newest radial, or by its volume's start.
- `volume_start_unix_ms` in the diagnostics trace held the upload time. It now holds the start the
  feed states, or null.

## The fault matrix

`app_survives_dropped_late_duplicate_and_stalled_sweeps_and_an_archive_pick_while_reconnecting`,
real app loop, Moore 2013-05-20 KTLX volumes, llvmpipe. Raw record: [observations.json](observations.json).

| Fault | Outcome |
| --- | --- |
| Every sweep delivered twice | Repeats change nothing |
| A sweep dropped | The gap keeps the previous pass, at its own time |
| The dropped sweep arrives late | Merged; no radial goes back in time |
| Primary goes silent | "stale source data"; the mirror takes over |
| Mirror offers an older volume | Refused; the newer picture stays |
| Mirror offers the whole interrupted volume | Accepted, 17 sweeps (the defect above) |
| Primary returns | It takes the pane back by itself |
| Archive scan picked while reconnecting | The pick holds; live returns only when asked |

A cut mid-volume is covered by the existing `app_primary_cut_mid_volume_falls_back_recovers_and_respects_archive`.

## Failure domains

| Source | Host | Served by | Role |
| --- | --- | --- | --- |
| Unidata chunks | `unidata-nexrad-level2-chunks.s3.amazonaws.com` | Amazon S3, us-east-1 | primary |
| Unidata archive | `unidata-nexrad-level2.s3.amazonaws.com` | Amazon S3, us-east-1 | completed-volume poll |
| NOAA TGFTP | `tgftp.nws.noaa.gov` | Apache at NOAA | fallback |
| HookEcho relay | operator's own | as it declares | optional backup |

The poll shares the primary's region, so **only TGFTP is on different infrastructure**. Everything
still shares the radar itself, the NWS network that carries its data, and this client's own
connection. Headers and addresses show different hosting; they do not certify independence.

## Latency, 2026-12-24

12 radars, one process each, 19:33 to about 19:45 UTC, optimised build, Linux container with 4
cores, llvmpipe. The full table, runs and counts are in
[latency-2026-12-24.json](latency-2026-12-24.json). Milliseconds:

| Unidata stage | Samples | p50 | p95 | p99 | Clock |
| --- | --- | --- | --- | --- | --- |
| Last radial → published | 997 | 1,690 | 6,388 | 20,084 | radar and S3 |
| Published → first byte | 997 | 866 | 6,981 | 13,072 | S3 to client |
| Last radial → first byte | 997 | 2,473 | 14,750 | 25,378 | radar to client |
| First byte → whole body | 997 | 39 | 82 | 86 | client UTC |
| Decode work | 1,009 | 18 | 50 | 384 | client monotonic |
| Receipt → accepted | 1,009 | 48 | 87 | 402 | client monotonic |
| Receipt → GPU completion | 1,009 | 55 | 96 | 571 | client monotonic |
| Last radial → accepted | 1,009 | 2,575 | 14,517 | 25,409 | radar to client |
| Receipt → visible | **0** | null | null | null | nobody watching |

One pane fell back to TGFTP on its own during the run and gave 4 observations, too few for a tail.

Reading it:

- **Clocks.** This machine's UTC was not checked against anything. 135 of the 997 "published → first
  byte" values are negative, so the clocks disagree or S3's whole-second stamp rounds across them.
  They are kept as measured. Rows that cross clocks include that unknown offset; rows on the
  client's monotonic clock do not.
- **"First byte"** is when the response headers were in. The first byte came no later.
- **Joining a volume** downloads many chunks at once, so 12 updates have no single first byte. They
  are counted as not measured.
- Acceptance waits for the loop's next pass, every 40 ms here. A windowed app is woken at once.
- GPU completion is a CPU renderer's. It says nothing about a real GPU.
- A percentile appears only when the sample can support it: 20 for p95, 100 for p99.

The same summary is in **Settings › Export diagnostics** as `live_latency_summary`, over the last
128 revisions of each pane.

## Collecting 1,000 observations on real hardware

One pane streams at a time, so run a process per radar. Ten to twelve radars reach 1,000 in about
ten minutes in precipitation mode.

```sh
export HOOKECHO_LIVE_UPSTREAM=1 HOOKECHO_OBSERVE_COUNT=1000 HOOKECHO_OBSERVE_MINUTES=20
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo test --release -p hookecho --lib --no-run      # prints the test binary's path
cd crates/hookecho
for s in KTLX KFTG KOKX KLOT KATX KMUX KFWS KFFC KAMX KBOX KPAH KDTX; do
  HOOKECHO_OBSERVE_SITE=$s <test binary> --ignored --exact \
    app::data_poll::live_observe_tests::observe_live_revisions &
done; wait
cd ../..; python3 scripts/certification/live_latency.py target/parity-review/live-latency/*.jsonl
```

Each file starts with the GPU, build and start time, and is written a line at a time, so a stopped
run still counts. The script pools files, drops a revision seen twice, and exits 3 below the
target. Record the machine's clock discipline (`chronyc tracking`, `w32tm /query /status`) beside
the result. For visible presentation, follow section 2 of
[operator-runs](../operator-runs/README.md), which films the screen.

## Checks

| Command | Result |
| --- | --- |
| `cargo test --workspace --no-fail-fast` | All pass (app library: 1,648 passed, 144 ignored) |
| `cargo clippy --workspace --all-targets -- -D warnings` | Clean |
| `cargo check --target wasm32-unknown-unknown -p hookecho --lib` | Compiles |
| `app_survives_dropped_…` (command below) | Pass, 22.6 s |
| `app_primary_cut_mid_volume_falls_back_recovers…` (same setup) | Pass |
| `HOOKECHO_LIVE_UPSTREAM=1 cargo test -p hookecho --lib app_real_primary_cut_mid_volume -- --ignored` | Pass, 90.6 s, against the real S3 feed and the real TGFTP |
| `python3 scripts/certification/test_live_latency.py` | 4 pass |

The fault matrix runs with a proxy that refuses everything, so nothing but the local servers can
answer:

```sh
cd crates/hookecho
HOOKECHO_APP_FAULT_CONTROL=1 HOOKECHO_MOORE_DIR=/path/to/moore-volumes \
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 \
NO_PROXY=127.0.0.1 cargo test -p hookecho --lib app_survives_dropped -- --ignored
```

## Not verified

- A real GPU, a window, a compositor, or the moment a pixel changed.
- The faults above on a phone or in a browser. The browser shares the changed code, but no fault was
  injected there.
- A relay backup. None was configured; its timing has no first byte, because a WebSocket hands over
  whole messages.
- Independence of the sources beyond their hosting.
- Nuxrad or any other product.

## Files

- `vendor/nexrad-data/src/aws/…`: arrival times on a downloaded object (marked `hookecho patch:`)
- `crates/wxdata/src/live.rs`: `Transfer`, `newest_radial_clock`
- `crates/hookecho/src/tgftp_provider.rs`, `app/data_poll.rs`, `app/radar_feed.rs`, `app.rs`
- `crates/hookecho/src/render/live_trace.rs`, `render/live_latency.rs` (new), `render/mod.rs`
- `crates/hookecho/src/app/live_fault_matrix_tests.rs`, `live_observe_tests.rs` (new)
- `scripts/certification/live_latency.py`, `test_live_latency.py` (new)

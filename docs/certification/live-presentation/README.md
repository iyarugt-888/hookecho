# From receipt to the screen: which live updates were really seen

Base `38c55567`. Measured 2026-12-26 on Linux: 4 × Xeon at 2.1 GHz, X.Org's virtual server (Xvfb
21.1.12), Openbox, llvmpipe through Vulkan. Three runs of the app in a real window.

**On X11, all 450 updates that arrived while the window was in view were read back from the screen:
median 37 ms, p95 45, p99 48, worst 58, from receipt.** An X server's screen here is memory: this is not a
monitor, a graphics card or a user's desktop. Until now visible presentation had zero samples.

## How a frame is matched

Every frame of the app carries a strip of black and white cells with its frame number, the number of
its drawing surface, and a check value. It is drawn in the same render pass as the maps. A second X
client reads that strip off the *screen*, about every 3 ms at worst, so anything over the window hides it.

The app's own trace says which accepted revision each pane drew first in which frame. A revision counts as
seen only when a strip is read from that frame, or from a later one before the next revision or an
archive scan takes the pane. Each time is the first look that found it; the look before is recorded too.

A strip with any one of its 64 bits wrong is refused.

## Results

| Platform | Seen | p50 | p95 | p99 | max |
| --- | --- | --- | --- | --- | --- |
| Linux, X11, software server and Vulkan | 450 of 450 | 37 ms | 45 ms | 48 ms | 58 ms |
| of these, KTLX pane | 300 of 300 | 35 | 45 | 48 | 58 |
| of these, KINX pane | 150 of 150 | 39 | 45 | 47 | 49 |
| Linux on Wayland, or with a real GPU and monitor | not measured | | | | |
| Windows, macOS, Android, browser | not measured | | | | |

| Situation, three runs together | Accepted | Seen | p50 |
| --- | --- | --- | --- |
| Steady, KTLX, then KINX, linked | 300 | 300 | 33 / 39 ms |
| KTLX while KINX is stalled | 30 | 30 | 38 |
| **Minimized** | 24 | 3, once the window was back | |
| Restored | 18 | 18 | 40 |
| **Covered but for its edge** | 24 | 3, once uncovered | |
| Uncovered | 12 | 12 | 38 |
| **Covered whole** | 24 | 3, once uncovered | |
| Uncovered | 12 | 12 | 32 |
| Resized: six new swapchains a run | 18 | 18 | 38 |
| Source clock an hour back, then put right | 24 | 24 | 34 / 38 |
| One sweep in three missing | 18 | 18 | 34 |
| Archive scan opened, five live sweeps sent | 0 | none may be | |
| Back to live | 18 | 18 | 33 |

**The control.** With only its edge showing, the app went on drawing. All 24 updates finished on the GPU,
and 21 of them were never on the screen. They are recorded as such, with the reason.

## Found on the way

- **The app's GPU time is not a bound on what is seen.** Its median, 51 ms, is later than the 37 ms at which the
  pixels were read, because the app asks about a frame's work only when it prepares the next one.
- **A window that is covered whole draws nothing,** like a minimized one. Updates merge meanwhile and
  the newest appears when the window is back.
- Restoring a minimized window did not change its size, so it is not counted as a new surface.

No product code changed for this.

## Files

`app/live_presentation_tests.rs` (new), its entry in `app/data_poll.rs`, two test-only dependencies in
`crates/hookecho/Cargo.toml` that were already in the build through eframe, and
`scripts/certification/live_presentation.py` with its test. Records: `x11-1` to `x11-3.jsonl.gz`, one
row for each revision; [summary.json](summary.json).

## Commands

```text
cargo test -p hookecho --lib a_strip_reads_back_only_whole
# HOOKECHO_MOORE_DIR set, the three proxy variables at http://127.0.0.1:9; writes
# target/parity-review/live-presentation/x11.jsonl; 31 s a run
xvfb-run -a -s "-screen 0 1280x800x24" bash -c 'openbox & sleep 1; \
  cargo test --release -p hookecho --lib app_frames_reach_an_x11_screen -- --ignored --nocapture'
python3 scripts/certification/live_presentation.py docs/certification/live-presentation/*.jsonl.gz
python3 scripts/certification/test_live_presentation.py
```

## Not claimed

- Light from a monitor. The compositor, scan-out and panel are not in these times.
- **The live feed.** The sweeps are recorded ones handed over by a scripted source, 60 ms apart. "Receipt" is
  when a decoded sweep was handed on, so download and decoding are not in these times.
- That the strip costs nothing: two 192-pixel rows are drawn and read back in each frame.
- The build had no link-time optimization, so the shipped one may differ.
- Anything about Nuxrad.

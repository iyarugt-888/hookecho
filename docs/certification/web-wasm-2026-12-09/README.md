# Browser/WASM check, 2026-12-09 (headless Chromium, software GPU)

Built from `feat/wsv3-redesign` at `5d7f2bfe` plus the WebGL2 relaunch fallback in the commit that
adds this file. `scripts/web/build.sh` was run with the pinned binaryen 130 `wasm-opt`
(`scripts/web/install-binaryen.sh`) and the size gate raised for the run. The bundle was served
by `hookecho --serve 8080 --web-root web` and driven by Playwright's bundled Chromium, headless,
on the Linux container. There was no GPU: WebGPU and WebGL2 both ran on SwiftShader. The
scripts are [boot.js](boot.js) and [drop.js](drop.js).

This is one headless browser on a software GPU. It is not the Windows walkthrough
([web-walk](../web-walk/README.md)), not a cross-browser check, and not a real-tab memory
measurement.

## Results

| Check | Result | Capture |
| --- | --- | --- |
| Bundle size | 16,740,387 bytes raw, 6,365,493 gzipped after `wasm-opt`. **Over the 4,500,000-byte gzip gate**; under the 18,000,000-byte raw budget. CI's web job runs on `main` only, so this branch has not met the gate | — |
| WebGPU boot (before the fix) | The device was lost right after start-up ("A valid external Instance reference no longer exists."). The device-lost handler reloaded with `?relaunched`, WebGPU was lost again, and the next buffer creation panicked: "HookEcho stopped: Uncaught RuntimeError: unreachable". A bare WebGPU page with the same flags kept its device, so the cause in the app is not found yet | [before-fix-panic.jpg](before-fix-panic.jpg), [console](console-before-fix.txt) |
| WebGPU boot (after the fix) | The same first loss, then the relaunch ran on WebGL2 ("relaunched after a lost GPU device: using WebGL2 this time"). The page came up on KTLX and streamed live: "live stream started for KTLX", 1.3° sweep chunk 5/6, Inspector on volume 20261209-232348. No panic | [webgpu-lost-relaunch-webgl2-live.jpg](webgpu-lost-relaunch-webgl2-live.jpg), [console](console-webgpu-relaunch.txt) |
| WebGL2 boot (no WebGPU adapter) | Booted on ANGLE/SwiftShader and streamed KTLX live, with the loop playing | — |
| Open Radar Volume by drop | Two real Level II files (KTLX 2013-05-20 20:03:56Z and 20:08:11Z) were dropped onto the canvas as a `DataTransfer`. Result: "2 of 2 file(s) opened". The panel listed "KTLX-F — 2 volumes — KTLX", archive mode, frame 1 / 2, and the source record (as written KTLX, VOLUME, position as recorded 35.33306°, −97.27748°, 388 m MSL, start/end, 17 sweeps, missing-value states) | [drop-two-level2-files.jpg](drop-two-level2-files.jpg), [console](console-drop.txt) |

## Findings

1. **WebGPU on SwiftShader loses its device at start-up.** The relaunch now falls back to WebGL2
   (`relaunch_backends` in `crates/hookecho/src/lib.rs`), so the page recovers instead of
   panicking. Why the device is lost is still open: a bare page under the same flags kept its
   device. The first-visit "Welcome" dialog also opened over the imported files.
2. **The gzip size gate fails on this branch** (6.37 MB against 4.5 MB). Deploying from this
   branch needs a trim or a deliberate budget change, and that is the maintainer's decision.
3. The console also shows an outage feed blocked by CORS (`ornl.opendatasoft.com`). It has no
   `Access-Control-Allow-Origin`, the same class as NOMADS in the October walkthrough.

## Still open for the browser

A walkthrough on a real GPU and a real browser that scrubs, reads a gate in 2D and section,
exports, and measures tab memory during a multi-file import. URL import against servers with and
without CORS headers.

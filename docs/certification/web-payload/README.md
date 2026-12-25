# The browser build: size, offline use and recovery

Measured 2026-12-24 and 25. Base `19c9f48f`. Chromium 159.0.8154.112, headless, SwiftShader (software
WebGPU and WebGL2, no graphics card), 4 × Xeon at 2.1 GHz, page and browser on one machine.

**The 4,500,000 byte target is not reached.** The download is 14% smaller, and `build.sh` still stops
at its budget check, as it should. So does the lite viewer's 80,000 byte check, which the base
already failed.

## Size

| Gzipped bytes, as `build.sh` measures them | Base | Now |
| --- | --- | --- |
| Main wasm | 6,518,563 | 5,616,231 |
| Main wasm, uncompressed | 17,191,858 | 14,047,379 |
| Lite wasm | 94,537 | 94,198 |

| First visit, median of 3 | Base | Now |
| --- | --- | --- |
| Bytes sent, with fonts, changelog, icon and the offline copy | 7,838,273 | 6,697,844 |
| Start to a running app | 1,107 ms | 984 ms |
| Second visit | 558 ms, 6,559 bytes | 545 ms, 7,972 bytes |
| New browser process, files kept | 536 ms, 3,490 bytes | 524 ms, 3,643 bytes |

The times are over a loopback connection and leave out what a real network costs. Nothing is hidden
from the totals: a file moved out of the wasm is counted in "bytes sent".

Where the bytes went:

- The changelog (148 KB) and most of the icon font (about 190 KB) are out of the wasm. The changelog
  is fetched after start-up. The icon font keeps only the icons the app names; a test fails when one
  is missing.
- `wxdata` is built at `s` and the rest at `z`. Decoding a KTLX volume took 229 ms before and 231 ms
  after (median of 8, Node). With everything at `z` it took 314 to 321 ms, so the decoders are not at `z`.
- `vendor/vello_cpu`, egui's text rasterizer, leaves out gradients, images, filters and blends **on
  wasm32 only**. Native builds compile the same published source, from the vendored folder.

What would reach the target: a WebGPU-only build at `z` measured 5,012,972 bytes and is still over,
while losing WebGL2. The rest needs features split into a second wasm file, which is a redesign and was
not tried.

## When things go wrong

`scripts/web/shell-check.mjs` drives the built folder in Chromium.

| Check | Result |
| --- | --- |
| Offline after one visit | starts; radar and a warning on screen stay; a Level II file opens offline |
| New version, visitor on the base version | 5,837,423 bytes fetched, then works offline |
| New version cut off half way, visitor on this version | the old version keeps working offline |
| The same, visitor on the base version | **fails**: the base's own service worker drops its files too early. It cannot be fixed from here; it ends once a visitor has this version |
| Download cut half way | retried, starts |
| Damaged download, damaged offline copy | the damaged file is replaced, starts |
| No WebGPU | starts on WebGL2 |
| GPU process lost on WebGPU | comes back by itself on WebGL2 |
| GPU process lost on WebGL2 | comes back by itself |

![A Level II file opened with no network](offline-new-visit.png)
![Live radar and layers after the network went away](offline-same-page.png)
![After the WebGPU device was lost](gpu-crash-webgpu.png)

Faults fixed on the way: Chromium reports a lost GPU as "destroyed", which the app took for a normal
shutdown and left a dead map. A stalled download waited for ever. A damaged file in the offline copy
was served again on every visit. `wasm_clock` failed on the base and now passes.

Features kept: nothing was removed from the browser build. The checks open the map, live radar,
layers, warnings, the timeline and file import; the other tools were not each opened in a browser.

## Commands

```text
bash scripts/web/build.sh                              # exits 1: over budget
HOOKECHO_WASM_BUDGET=9000000 bash scripts/web/build.sh # only to reach the lite build; exits 1 there
node --test web/*.test.mjs                             # 17 pass
hookecho --serve 8090 --web-root web                   # answers /proxy/ for live data
node scripts/web/shell-check.mjs web --old <base web> --level2 KTLX20130520_194655_V06.gz \
  --proxy-to http://127.0.0.1:8090 --out shots
node scripts/web/shell-check.mjs web --old <earlier build of this version> \
  --only "an upgrade that is cut off keeps the old version"
```

Every number of the full run: [shell-check.json](shell-check.json).

## Not claimed

- Any time on a real graphics card, a phone, a slow network, or in Firefox or Safari.
- That Cloudflare serves these exact byte counts; it may compress differently.
- Anything about Nuxrad.

# The browser build: size, offline use and recovery

Measured 2026-12-24 and 25. Base `19c9f48f`. Chromium 159.0.8154.112, headless, SwiftShader (software
WebGPU and WebGL2, no graphics card), 4 × Xeon at 2.1 GHz, page and browser on one machine.

**The 4,500,000 byte budget is met,** and `build.sh` passes with both of its original budgets as they
were. A visitor waits for 4,111,168 bytes of wasm instead of 6,518,563. The other 1,497,506 come right
after the start, and a new third budget covers the two together, so that moving code cannot hide it.

## Size

| Gzipped bytes, as `build.sh` measures them | Base | Now | Budget |
| --- | --- | --- | --- |
| Wasm needed to start | 6,518,563 | 4,111,168 | 4,500,000 |
| Wasm loaded after the start | none | 1,497,506 | |
| Both | 6,518,563 | 5,608,674 | 5,850,000, new |
| Lite viewer | 94,537 | 71,828 | 80,000 |

| First visit, median of 3 | Base | Now |
| --- | --- | --- |
| Bytes sent in all, with fonts, changelog, icon and the offline copy | 7,838,273 | 6,695,410 |
| Start to a running app | 1,075 ms | 880 ms |
| Second visit | 550 ms, 6,559 bytes | 520 ms, 8,198 bytes |
| New browser process, files kept | 510 ms, 3,490 bytes | 504 ms, 3,852 bytes |

The times are over a loopback connection and leave out what a real network costs.

## Two files

`scripts/web/split.py` divides the finished wasm with Binaryen's `wasm-split`, the same pinned Binaryen
that `wasm-opt` comes from. The first file holds what a recording of the app called
(`scripts/web/start-functions.txt`) and, called or not, all drawing, radar decoding, live, warning,
error, network and location code. `web/wasm-rest.js` loads the second as soon as the app runs.

- **Radar and warnings never need the second file.** A check withholds it for good and goes through
  the start, live radar, the map, seven products, 12 seconds of failing data requests, the warning list
  and a warning, and playback. It passed 7 of 7 times on the final build, and the WebGPU start 7 of 7.
- **A tool opened too early still works.** The page then loads the second file on the spot and stands
  still meanwhile: on a slow line that can be seconds. Offline, with no copy yet, it says so and asks
  for a reload. That can only happen on a first visit cut off in between.
- **Code the list does not know goes to the second file.** So the list may lag behind the app without
  breaking it; `split.py` says when it has become too old.
- Without Binaryen the page is built as one file and works, over the budget.

![Live radar and a test warning, without the second file](without-rest.png)

Where the bytes went:

- The changelog (148 KB) and most of the icon font (about 190 KB) are out of the wasm. The changelog
  is fetched after start-up. The icon font keeps only the icons the app names; a test fails when one
  is missing.
- `wxdata` is built at `s` and the rest at `z`. Decoding a KTLX volume took 229 ms before and 231 ms
  after (median of 8, Node). With everything at `z` it took 314 to 321 ms, so the decoders are not at `z`.
- `vendor/vello_cpu`, egui's text rasterizer, leaves out gradients, images, filters and blends **on
  wasm32 only**. Native builds compile the same published source, from the vendored folder.

- The lite viewer reads and writes its few decimals itself (`nexrad_level3::decimal`). The standard
  library's exact float conversions had brought 20 KB of tables and code. Tests compare the two over
  1.8 million numbers. The storm table of the full app, native too, now goes through the same parser.

## When things go wrong

`scripts/web/shell-check.mjs` drives the built folder in Chromium.

| Check | Result |
| --- | --- |
| Offline after one visit | starts; radar and a warning on screen stay; a Level II file opens offline |
| New version, visitor on the base version | 5,683,154 bytes fetched, then works offline |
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
bash scripts/web/build.sh                              # exits 0
node --test web/*.test.mjs                             # 22 pass
python3 -m unittest discover -s scripts/web -p "test_*.py"
cargo test -p nexrad-level3 -p hookecho-lite
hookecho --serve 8090 --web-root web                   # answers /proxy/ for live data
node scripts/web/shell-check.mjs web --old <base web> --level2 KTLX20130520_194655_V06.gz \
  --proxy-to http://127.0.0.1:8090 --out shots
node scripts/web/shell-check.mjs web --old <earlier build of this version> \
  --only "an upgrade that is cut off keeps the old version"

# When a check reports a call to the second file, look its number up in target/wasm-stand-ins.txt, then
HOOKECHO_KEEP_NAMED_WASM=/tmp/named.wasm bash scripts/web/build.sh
node scripts/web/shell-check.mjs web --proxy-to http://127.0.0.1:8090 --level2 <file> \
  --record /tmp/named.wasm --out /tmp/rec --only "cold and warm,offline after,without the second"
python3 scripts/web/split.py --record /tmp/named.wasm /tmp/rec/*.prof
```

Every number of the full run: [shell-check.json](shell-check.json).

## Not claimed

- Any time on a real graphics card, a phone, a slow network, or in Firefox or Safari.
- That Cloudflare serves these exact byte counts; it may compress differently.
- That no rare path of the radar and warning flows is in the second file. One would show as a short stop.
- Anything about Nuxrad.

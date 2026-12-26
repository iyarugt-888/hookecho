# The browser's second wasm file: missing, damaged, stale or slow

Base `38c55567`, plus the two commits before this one. Measured 2026-12-26: Chromium 159.0.8154.112, headless, SwiftShader, 4 × Xeon,
page and browser on one machine. Binaryen 130, wasm-bindgen 0.2.126. "Previous build" is the one of
`47890c9`, the first in two files.

**The production build passes all three budgets, which were not changed,** but it had a fault the integration
brought in, and two that were there before. All three are fixed in `web/` and `scripts/web`.

| Found | Now |
| --- | --- |
| **The app needed the second file to start.** Newer code calls a helper the start list did not know. Without that file, no first visit got as far as a radar | The list was recorded again: 54 more functions in the first file. The start and the radar, warning and playback tour do without the second file |
| **A tool clicked while the second file could not be had stopped the app,** and what was open was lost | The app holds still, asks, and tries again on OK. The tool then opens in the same page |
| **A changed file was not noticed if it still ran.** Another build's file can put wrong functions in place | Both files must match the digest in their name, or are fetched again |
| On a slow line the offline copy downloaded beside the app | It waits until app and tools are there |

![A volume opened after the retry, and a tool opened after it](after-retry.jpg)

## Size

| Gzipped bytes | Before the list was redone | Now | Budget |
| --- | --- | --- | --- |
| To start | 4,129,504 | 4,133,736 | 4,500,000 |
| Both files | 5,649,823 | 5,648,790 | 5,850,000 |
| Lite viewer | 71,859 | 71,859 | 80,000 |

## A broken second file and a first click

Each time: live radar and a test warning are loaded, then a saved Level II volume dropped on the map, which is
the first thing to need the file. It is still broken at the first question and whole at the second.

| The second file is | Radar on screen | Questions | After OK |
| --- | --- | --- | --- |
| Missing (404) | yes | 2 | volume opens, then a tool; same page, same memory |
| The host's page, sent with 200 | yes | 2 | same |
| Changed by one byte | yes | 2 | same |
| Cut off half way | yes | 2 | same |
| An older build's | yes | 2 | same |

While the question is up nothing on the page moves, new warnings included. Cancel stops the app, as any
failure did before, and the question says so.

## Slow line

1.6 Mbit/s with 150 ms before each answer, one line for everything, live KTLX data. Median of 3, both builds
at the same time; no range was wider than 0.25 s except where given.

| From opening the page | Previous build | Now |
| --- | --- | --- |
| First visit: app runs | 34.9 s | **22.4 s** |
| answers clicks | 35.5 s | **22.7 s** |
| **first radar** | 37.1 s | **26.6 s** |
| **tools ready** | 35.2 s | **54.1 s, later** |
| Second visit: app runs | 1.0 s | 0.9 s |
| answers clicks | 2.0 s | 2.2 s (1.4-2.7) |
| first radar | 1.6 s | 1.5 s |
| tools ready | 1.2 s | 1.4 s |

**The cost:** radar, map and loop now go ahead of the tools. A tool clicked in that half minute freezes the page
until its file is there.

"First radar" is the first volume or live piece decoded, plus three frames. "Answers clicks" is the start of the
first half second in which nothing would have waited 100 ms. Every file, with size and times:
[results.json](results.json).

| A new version since the last visit | |
| --- | --- |
| Slow line: app runs | 30.0 s |
| New version stored / fetched | 30.2 s, 5,804,755 bytes |
| Visit after that | 1.4 s |
| Upgrade cut off half way | the old version still works offline |

## A check that did not check

`shell-check.mjs` waited for the offline copy with a test that said yes at once, whatever the answer. It passed by luck
of timing. The waits are real now, and the upgrade checks still pass.

## Files

`web/wasm-rest.js`, `web/boot-load.js`, `web/index.src.html`, tests of the first two;
`scripts/web/shell-check.mjs`, `smoke.mjs` (fails if a start needs the second file) and
`start-functions.txt`. No Rust code.

## Commands

```text
bash scripts/web/build.sh                          # exits 0
node --test web/*.test.mjs                         # 26 pass
python3 -B -m unittest discover -s scripts/web -p "test_*.py"
hookecho --serve 8090 --web-root web               # live data for the next one
node scripts/web/shell-check.mjs web --old <build of 47890c9> --level2 KTLX20130520_194655_V06.gz \
  --proxy-to http://127.0.0.1:8090 --out shots     # 19 of 19 pass
```

## Not claimed

- Any time on a real network, phone or graphics card, or in Firefox or Safari. There a question may look
  different, and a page embedded in another site may not be allowed to ask: the app then stops, as before.
- `smoke.mjs` was not run: it needs Puppeteer, which is not installed here. CI runs it.
- That a visitor whose page is older than the last deploy can get their second file, if the host has
  deleted it and the offline copy is not complete. They are asked, and must reload.
- Anything about Nuxrad.

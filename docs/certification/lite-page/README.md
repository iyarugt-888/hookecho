# Lite page: evidence

The page: [`web/lite`](../../../web/lite/) (deployed at `/lite/`). It shares the Rust raster and
the NST storm-cell decoder with the watch and the car ([`crates/hookecho-lite`](../../../crates/hookecho-lite)).

| Check | Platform | Commit | Result |
| --- | --- | --- | --- |
| Correlation coefficient (N0C) button and storm cell tracks | Linux container, headless Chromium (Playwright), the `web` profile wasm built with `wasm-bindgen --target web`, served with a local `/proxy` that forwards to the same three hosts | `16e0bca2` | **passed**: no console errors. KTBW (2026-12-10 07:47Z, 5 of 6 frames in) draws each tracked cell on its echo core with its speed, and the dashed 15–60 minute tracks run north-east along the line. KJAX with **CC** draws the N0C loop in the St. Louis table (near 1.0 dark, ~0.96 red) with the cells over it |
| Rotation detections (NMD) | same | this change | **passed**: no live radar reported rotation (TBW, JAX, MLB, AMX NMD at ~08:00Z were empty), so the page was fed the real KTLX NMD fixture through a Playwright route: its one MDA decodes to 35.605, −95.978 and is drawn as a yellow ring about 120 km east-north-east of KTLX, near Okmulgee. No console errors |
| On a deployed `/lite/` | — | — | **not run**: this change is not deployed |

Storm cells over reflectivity, KTBW:

![KTBW storm cells](storms-ktbw.jpg)

Correlation coefficient with storm cells, KJAX:

![KJAX correlation coefficient](cc-kjax.jpg)

A real KTLX MDA detection (the `nmd_tlx.l3` fixture) drawn as a mesocyclone ring:

![KTLX mesocyclone](rotation-ktlx.jpg)

# HookEcho for Wear OS

A standalone watch app for Wear OS 3 and later, built for large round watches such as the Pixel
Watch (Pixel Watch 4 ships in 41 mm and 45 mm; the layouts are drawn and checked at 456 × 456 px,
the large size). It needs no phone app, no Play Services and no account. It fetches NEXRAD Level 3
super-res reflectivity (N0B) or velocity (N0G) from the public Unidata bucket, the same source as
the [lite page](../../web/lite/), and USGS basemap tiles. Nothing else leaves the watch.

The radar pixels come from the same Rust code as the lite page:
[`crates/hookecho-lite`](../../crates/hookecho-lite) (`raster.rs`). It is loaded as
`libhookecho_lite.so` through JNI (`android.rs` ↔ `LiteRaster.kt` in [`../lite`](../lite), the core the watch shares with [Android Auto](../auto/README.md)), so the colours come from the
same `.pal` tables as the desktop and phone app. The screens are Compose for Wear OS.

## What it does

| Surface | What it shows | How to use it |
| --- | --- | --- |
| **Map** (app) | The newest 4–10 scans of the chosen site, looping over a dimmed topo map, plus the site (white dot), your position (blue dot) and the scan time and age | **Drag** to pan, **turn the crown** to zoom, **double tap** to zoom in, **tap** to read the gate under your finger (`37.5 dBZ`, `-39 kt inbound`, `Range folded`, `Below threshold`, `No data`, plus the distance from the radar). **❚❚/▶** pauses the loop and **⚙** opens the settings. The crown press leaves. Swipe-to-close is off on the map because a drag pans |
| **Radar settings** | Product (reflectivity / velocity), site (nearest, or pick one from the 30 nearest), loop on/off, frames (4/6/10), loop speed, radar opacity, basemap (topo / shaded relief / none), velocity unit (kt / m/s / mph), use my location, tile refresh interval, refresh now | Tap a chip to change it; swipe right to go back |
| **Radar tile** | The newest scan around you over the map, the strongest echo within 15 km ("38 dBZ near you") and the site, product and age | Add it from the tile picker; tap to open the map |
| **Complication** "Radar near you" | Short text: the strongest echo within 15 km (`38` / `dBZ`). Long text: the site, value and age. Small image: the radar picture | Add it to a watch face; tap to open the map |

The tile and complication read a snapshot that a WorkManager job writes every 15, 30 or 60
minutes (your choice), and only when online. A glance at the wrist costs no network and no
decode. The map refreshes the loop every two minutes while it is open.

## Build and install

```sh
android/build-wear.sh                 # Rust lite raster for arm64 + armv7, tests, release APK
adb connect <watch-ip>:<port>         # Wear OS: Settings › Developer options › Wireless debugging
INSTALL=1 android/build-wear.sh
```

The release APK is shrunk with R8 (about 3.6 MB). CI builds it next to the phone APK
(`HookEcho-wsv3-wearos.apk` on the rolling `wsv3-latest` release).

## Tests

- `WearLogicTest` (JVM) covers the map maths (pan follows the finger, crown zoom clamps, tiles
  cover the round screen at fractional zoom), bucket keys and the bucket's site codes, the site
  registry, reading text, settings cycling and the snapshot record.
- `ScreenshotTest` (Paparazzi, no emulator) renders the map, the settings and the site picker on a
  456 px round screen. The map uses a real KATX scan from 2026-12-09 17:27:21Z, rasterised by the
  Rust code with `cargo run -p hookecho-lite --example watch_frame`, over real USGS tiles.
  `./gradlew :wear:recordPaparazziRelease` writes the images.
- `crates/hookecho-lite` (`cargo test -p hookecho-lite`) covers the raster: an off-centre view, a
  real N0G product's values, folds and gaps, and refusing junk.

Not yet run: the app on a physical watch or a Wear OS emulator. This container has no KVM, and
there is no watch to pair. The tile and complication have not been seen on a watch face. See
[`docs/certification/wearos`](../../docs/certification/wearos/README.md).

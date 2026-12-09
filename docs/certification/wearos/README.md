# Wear OS app: evidence

The app and how to use it: [`android/wear/README.md`](../../../android/wear/README.md).

| Check | Platform | Commit | Result |
| --- | --- | --- | --- |
| Rust lite raster (host) | Linux container | this change | **passed**: `cargo test -p hookecho-lite`, 5 tests, including a real N0G product (values in ±64 m/s, folds and gaps read as such, junk refused) and an off-centre view whose radar pixel and centre distance check out |
| Rust lite raster (Android) | cross-compiled, NDK r26d | this change | **built**: `libhookecho_lite.so` for arm64-v8a (436 KB) and armeabi-v7a (316 KB), 10 JNI exports each; clippy clean for `aarch64-linux-android` |
| Watch logic | JVM (Gradle, AGP 8.5.2) | this change | **passed**: `WearLogicTest`, 8 tests |
| Watch screens | Paparazzi / layoutlib, 456 px round at 2× | this change | **rendered**: map, settings and site picker (below). The map is a real KATX N0B scan (2026-12-09 17:27:21Z, strongest 42.5 dBZ in view) over real USGS topo tiles |
| Release APK | Gradle `:wear:assembleRelease` | this change | **built**: 3.6 MB after R8, both ABIs' `.so`, the site registry in assets; JNI class and method names kept |
| Bucket site codes | live Unidata bucket | this change | **checked**: every four-letter site drops its first letter (TLX, HMO, GUA, JUA have keys; PHKI, TJUA as written have none). This fixed the lite web page too, which showed nothing for Alaska, Hawaii, Guam or Puerto Rico |
| Pixel Watch 4 (45 mm), physical | — | — | **not run**: no watch available to this session |
| Wear OS emulator | — | — | **not run**: no KVM in this container |
| Tile and complication on a watch face | — | — | **not run**: they need a watch or an emulator |

Map: drag pans, the crown zooms, a tap reads the gate:

![map](map.png)

Radar settings and site picker. On the watch these are scaling, crown-scrollable lists; the
renders use the same rows in a plain column, because a single layoutlib frame never runs the
scaling list's first scroll:

![settings](settings.png) ![sites](sites.png)

The tile picker's preview, made from the same scan and tiles. Its number is illustrative:

![tile preview](tile-preview.png)

# Station integration after assignments 13–20

The merge combines `9ef19c07` and `09d1e18d`. It preserves the watch source checks, age checks, Android Quick Settings compatibility change and experimental labels on relayed weather markers.

## Findings from the integration run

The full Forecast sheet left so little map on a 320×480 portrait layout that the location button covered the radar picker and the tools button reached the sheet handle. The portrait overlay now checks actual remaining height before drawing the tool column. When space runs out it closes expanded tools and keeps the top picker and playback row. Lowering the sheet restores the tools. The small-screen forecast test checks both the normal and constrained cases.

The Android screen reader bridge could give up permanently if the activity or surface was unavailable at first paint. It now waits for up to six scheduled retries, from 100 to 3,200 ms. Success and binding errors both stop retries. The timing tests exercise an intervening repaint, success and exhaustion. The JNI field signature matches the packaged GameActivity 3.0.5 class. An Android native build and physical TalkBack check are still needed for this change.

## Independently exercised here

- The initial merge passed 1,677 Rust app tests. Twenty normally ignored scenarios were also run in separate processes on software Vulkan. These comprised three strict archive cases, marker disclosure, five accessibility cases, five point forecast cases, four HRRR comparison cases and two volume playback paths.
- The final rebuild passed 1,679 Rust app tests. The updated three-screen forecast test, two accessibility scenarios and HRRR comparison were rerun successfully. The Moore tilt equivalence test also passed. The remaining initial scenarios were not repeated after the two UI fixes.
- Each volume path completed 72 scan sets across forward, reverse and scrub paths, both cold and warm. The reports recorded zero missing scans, mixed scans or blank passes. These are debug-build behavior checks. The phone tests use mock providers and synthetic HRRR fields.
- The Wear OS release suite passed all 354 tests. Browser tests passed 26 cases. Python passed 42 verification, 13 certification and three web tests. The frozen detector check passed. No new tornado detection rates were measured.

## Evidence and limits

The following measurements are from the contributed reports.

- [Phone forecasts](../forecast-phone/README.md) and [comparison](../model-runs/README.md) cover ordinary open, stale and unavailable data, and consistent valid times. A partial point comparison transferred 123.9 MB in the public-data run. This remains expensive on cellular.
- [Phone accessibility](../phone-a11y/README.md) covers the app's accessibility tree. Modal focus containment and physical device testing remain open.
- [Volume playback](../volume-throughput/README.md) reports gains for linked and warm paths. Cold smooth-volume speed was inconclusive.
- [Archive stepping](../archive-stepping/README.md) reports five-step median totals falling from 30.0 to 22.6 seconds backward and from 30.1 to 23.9 forward at 2500 kB/s.
- [Presentation](../live-presentation/README.md) measures the X11 virtual screen. [Web recovery](../web-second-file/README.md) covers a missing or inconsistent second WebAssembly file. Neither test establishes physical phone latency.
- [Marker disclosure](../marker-disclosure/README.md) changes wording. The [detector holdout](../../verification/marker-holdout/results.md) remains the reference for misses and false positives.

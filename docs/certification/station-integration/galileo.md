# Integration checks for assignments 5–12

The eleven commits from `19c9f48..47890c9` share the prior Station baseline. The integration adds a phone alert fix. Android can deny a foreground start before creating the service. Enabling alerts now schedules the alarm and worker first. A refused request records the failure and leaves polling available. The regression test simulates a SecurityException, checks the alarm and exercises worker delivery. Device scheduling can still delay warnings.

## Checks run in the integration workspace

- Android Gradle release unit tests passed for the phone (71) and Wear OS (348). These include Robolectric simulations. Samsung and Pixel background restrictions, real crown behavior, large fonts, battery use and physical screen fit remain device checks.
- Rust app tests passed (1,662). Of the 151 ignored, seven were run separately on software Vulkan. They covered dropped inputs, all three strict archive scenarios, pinned program output, switching scenes and scan identity in decoded MP4 and GIF output. The export check also stopped a recording on a product change. Software rendering establishes behavior only.
- Six GIS tests passed. GDAL opened five exported GeoJSON files with nine features each in EPSG:4326.
- Python checks passed for verification (42), certification (11) and web (3). The Node web suite passed. The production web payload and throttled upgrade path still need a fresh measurement.
- The frozen detector input and source check passed. The [271-window results](../../verification/marker-holdout/results.md) come from the contributed run. At any tier the marker detected 34 of 142 QLCS tornadoes and 59 of 113 supercell tornadoes. Absence of a marker gives no assurance of safety. Keep official warnings independent.

## Open performance questions

The [live report](../live-fault-matrix/README.md) measures GPU completion. It has no observed display times. The [archive report](../strict-archive/README.md) shows slower repeated linked stepping on a constrained link despite better cold loading. Reproduce both on target hardware before drawing competitive conclusions. No Nuxrad timing comparison was possible.

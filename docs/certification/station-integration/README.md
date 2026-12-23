# Station integration replay

Measured on the tree `6233127ee43d4166b01e036176a30c419ec4ab48` after the compact run picker, before grouping simultaneous provider errors. Playback code is unchanged by the notice work. The CPU renderer and debug build were sharing a cloud machine with another low-priority build. Use these traces for consistency checks only. They cannot predict phone or discrete GPU speed.

| Mode | Passes | Scan changes | Mixed scans | Blank 3D | Section behind map | Pass p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Strict single radar | 81 | 6 | 0 | 0 | 0 | 369 ms |
| Fluid linked radars | 38 | 34 | 35 | 37 | 35 | 1027 ms |
| Strict linked radars | 80 | 6 | 0 | 0 | 0 | 350 ms |

[Single radar trace](strict.json) and [linked trace](linked-radars.json). Each window lasted about 15 seconds at a requested 4 scans per second. The harness counts application render passes and distinct map scan changes separately. Strict mode held complete sets while work finished. The linked run reached about 0.4 scan changes per second. Fluid mode advanced the map faster while losing the section and volume correspondence. Use strict mode for synchronized interpretation. Repeat in release on a physical GPU, check cold and warm starts in both orders, and require matching source revisions alongside any throughput improvement.

## Reproduce

Use a separate process per test with a working Vulkan adapter. Set HOOKECHO_MOORE_DIR to the directory containing the six KTLX and six KINX NOAA Level II files named in [the rig](../../../crates/hookecho/src/app/linked_playback_tests.rs). It loads the files directly. Disable network traffic with the proxy settings the rig checks.

```sh
export HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9
cargo test --locked -p hookecho --lib gpu_strict_playback_moves_every_view_together -- --ignored --nocapture
cargo test --locked -p hookecho --lib gpu_strict_linked_radars_move_together -- --ignored --nocapture
cargo test --locked -p hookecho --lib late_archive_answers_never_reach_the_screen -- --ignored --nocapture
HOOKECHO_PHONE=1 HOOKECHO_UI_OFFLINE=1 cargo test --locked -p hookecho --lib gpu_phone_station_at_every_shape -- --ignored --nocapture
```

The last command skips waiting for a live scan. The proxy settings simulate an outage. Check the resulting images under target/ui-review, including the visible model, field and run on both phone orientations. This checks layout under simulated failure. Real device input, GNSS, battery and network timing require separate trials.

## Additional failure and smooth-volume runs

The follow-up used the same twelve local files and software adapter with the point forecast changes applied. The test for scrubs, gaps and changes passed. It exercises 30 rapid playhead changes, cancellation of a worker, a missing scan during pause and playback, restoration of that scan, a product change and a switch to KINX. An empty map during a radar switch is permitted only when its old section has also cleared.

The [smooth map run](strict-smooth.json) showed 7 scan changes in 20.15 seconds, 119 passes, zero mixed passes, zero blank 3D passes and zero passes with the section behind. Pass p95 was 354 ms. Compilation overlapped part of this debug run. This is a consistency result. It misses the requested 4 scans per second.

Using the same environment and proxy settings as above, run these in separate processes.

```sh
cargo test --locked -p hookecho --lib gpu_strict_playback_survives_scrubs_gaps_and_changes -- --ignored --nocapture
cargo test --locked -p hookecho --lib gpu_strict_playback_holds_for_the_smooth_map_volume -- --ignored --nocapture
python scripts/certification/playback.py target/linked-playback --smooth
python scripts/certification/playback.py target/linked-playback --smooth --min-scans-per-second 4
```

Use a clean report directory or check the dates of all three JSON files. The checker validates metrics from successful runs. It does not run the harness or infer which revision created them. The command with the rate threshold is expected to fail on the saved software-rendered results.

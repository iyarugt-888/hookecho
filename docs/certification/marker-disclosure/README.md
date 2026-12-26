# What the app says around the experimental tornado marker

Assignment 17. Base `ee4f69c5`. Evidence used: [the holdout](../../verification/marker-holdout/results.md), read only.

## Where a marker could be mistaken for something else

| Surface | Before | Now |
| --- | --- | --- |
| Banner | "New ⚠ Tornado confirmed" in the same red card as an official warning, stacked in arrival order | "Experimental marker: ..." in a grey card, always below official ones |
| Push, ntfy, Discord, Slack, Matrix | "⚠ Tornado debris", then a place | Says experimental in the title; the body has the scan time, the official warning there or not, and that it is not a warning |
| An archived or stalled scan | **Raised the live banner, sound and push** | Never alerts past 25 minutes; from 15 it says "old scan, N min ago" |
| Map and so any stream, output window or saved picture | "Tornado confirmed · 84" | "Signature near a tornado report · 84/100" with "Experimental · scan 20:22Z" under it; the letter C is R |
| Marker's card and hover | Verdict and evidence only | First the official tornado warning there, then the scan time, what it is not and how often it was wrong |
| Storm inspector | "Tornado: Tornado confirmed" in warning colour, above the warnings | Official warnings first; "Marker (experimental)" in plain ink |
| Storm inspector, none found | "no uniquely associated detection" | "none tied to this storm. No marker is not an all-clear" |
| Warnings that could not be fetched | "none over it" | "not loaded" |
| History explorer, log, KML, message text | "Tornado #2", "Tornado confirmed" | "Signature track #2", the new names, and the disclaimer |
| Saved case, local API | Tier only | The tiers are unchanged for readers of the format; the bundled README and the API note say what they are |
| Watch tile and list | "Tornado likely 12 km SW", age since the phone sent it, "Quiet", "no detections" | "Experimental · Likely tornado signature 12 km SW", the scan's age, "No markers" |
| Settings | "Tornado ID" | "Tornado ID (experimental)" with the disclaimer and error rates |
| Broadcast crawl | Official warnings only | Unchanged |

The error rates quoted are the holdout's: 18 to 52% of tornadoes found and 29 to 71% of markers
false across the five sets with tornadoes. A test reads them out of the published table.

![Archived marker, its card, and an official banner above an experimental one](screens.jpg)

## The four cases

`gpu_marker_disclosure` runs the app on the real Moore scan of 2013-05-20 20:20Z.

| Case | Result |
| --- | --- |
| No marker under a warning | The warning stays; nothing is raised or called clear |
| Marker, no warning | "No official tornado warning loaded here" |
| Stale scan | "old scan ..., 20 min ago"; at 40 minutes no alert |
| Archived event | Marker shown and dated; no banner, sound or push |

Also: an expired warning is not called in effect, and an empty warning list reads as not loaded.
One Moore scan alone gives a Possible, which does not alert, so the alert checks use a
copy of that marker raised to Likely.

## Frozen files

None edited; no threshold, score or tier rule changed. `holdout.check_frozen()` passes.
Two sentences from frozen files still say "tornado" in the evidence list, such as "1 more rotation
column within 15 km read as this same tornado". Changing them would break the freeze.

## Commands

    cargo test -p hookecho --lib marker_words
    HOOKECHO_MOORE_DIR=<dir> HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 \
      cargo test -p hookecho --lib gpu_marker_disclosure -- --ignored
    cd android && gradle :wear:testDebugUnitTest --tests '*WearLogicTest*'
    python3 -c "import sys; sys.path.insert(0,'scripts/verification'); import holdout; holdout.check_frozen()"
    cargo test --workspace

## Not verified

No push was sent to a real service and no real watch or phone was used. Whether people read the new
words as meant has not been tested with anyone. The marker's sound is unchanged. The phone
sends the detector's own tier names to the watch, so a watch without this update still shows the old ones.

## Files

New `marker_words.rs`, `app/marker_disclosure_tests.rs`. Changed under `crates/hookecho/src`: `app/{detector_markers,detectors,alerts_watch,local_api,report}.rs`,
`app/chrome/chips.rs`, `app/chrome/dock/{cell,storms}.rs`, `app/tornado_{history,history_projection,history_window,log_window}.rs`,
`tornado_{events,history}.rs`, `tornado_log/track.rs`, `ui/layer_options.rs`; under `android/wear`: `Relay`, `RelayListener`, `Snapshot`, `StormsScreen`, `SettingsScreen` and `WearLogicTest`.

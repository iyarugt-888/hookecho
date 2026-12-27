# Competitive implementation and evidence checklist

The integration target is `feat/wsv3-redesign`. Preserve account-free public use, local preferences, real watch radar and explicit model runs. The Station dock is the phone target. Keep the other layouts compatible. [Next Opus assignments](opus.md) identify independent changes and dependencies.

[Integration checks for assignments 5–12](../../docs/certification/station-integration/galileo.md)

[Integration checks for assignments 13–20](../../docs/certification/station-integration/opus20.md) and [paired complication editor](../../android/COMPLICATION_STUDIO.md).

[Integration checks and feature entry points for assignments 21–28](../../docs/certification/station-integration/opus28.md)

## What to try first

1. On a clean Android install open Station in portrait. The resting bottom row should occupy 48 logical points above system insets. Play and Models stay visible. Drag the timestamp to seek, open the extra controls, pin them, unpin and wait three idle seconds. Check Back, a keyboard, a display cutout and rotation while scrubbing. Repeat at widths 320, 360, 390, 412 and 480 and large font scales. Measure usable map height in each state. Landscape has a separate side panel.
2. Tap Models once. Check HRRR simulated reflectivity on first use, then another product, a pin, a recent choice and a previous run. Confirm the displayed valid time across runs and check out-of-range leads, missing frames, rapid reversals and battery saver. Observe demand versus speculative requests. Return to radar.
3. From live radar tap the forecast icon. Check the map center, issuance, local hours, the next precipitation probability of at least 30% and up to 48 hours of cards. Compare official forecasts and model guidance separately. Exercise missing values, local midnight, daylight saving changes and an outage.
4. On Wear OS test Auto with coarse permission, denied permission, a moving location and an old fix. Repeat with a fixed pin and location off. Check the radar tile, tapped panel, warning, nearest storm and watch face across expiry and a worker restart. Interrupt a snapshot write and verify the prior complete generation remains readable. Confirm Level III and manual model runs still work standalone.
5. In archive and 3D load the Moore fixture, jump far ahead, reverse and return to live. Confirm late responses cannot replace the selected scan. In strict playback inspect the source revision in each pane, volume and section through a missing scan. Repeat with a constrained and an open connection. Track first usable frame, bytes, p95 seek time and peak memory separately.

## Remaining release evidence

| Area | Required next evidence |
| --- | --- |
| [Mobile](../mobile/README.md) | Physical phone and round watch recordings, delivery during Doze and reboot, touch and rotary parity, TalkBack, battery and thermal results. Include Auto separately. |
| [Live radar](../live-radar/README.md) | Independent outages and recovery, capture through presentation, observed p50/p95/p99 with sample sizes. |
| [Models and satellite](../models-satellite/README.md) | Run availability and latency by field, forecast correctness against source, coverage outside CONUS and missing products. |
| [Radar analysis](../radar-analysis/README.md) and [storm analysis](../storm-analysis/README.md) | Verify heights, missing gates, cross sections and track continuity. Freeze the shipped detector for an independent holdout. [Development evidence](../../docs/verification/detector-evidence.md) cannot establish operational accuracy. |
| [GIS](../gis/README.md) and [broadcast](../broadcast/README.md) | Independent file readers, reproducible case restoration, monitor failure and actual exported frames. |
| [Certification](../certification/README.md) | Full-app soaks, web budgets, platform builds, privacy and offline checks, installation, migration, automation and documentation review. |

Use identical locations, events, network limits and devices for paired competitor trials. Record exact versions and warm/cold cache states. Compare Android task completion with WeatherWise and archive, storm and volume work with Nuxrad when accessible. Screenshots can establish steps and visibility. They cannot establish speed. Record watch capabilities on an actual device with the phone disconnected.

## Recording scores

Run `python scripts/certification/scorecard.py` for status or add `--require-pass` to fail while any category is pending. Empty records in [evidence.json](evidence.json) mean unverified. For each category supply the reviewed revision, reviewer, nonempty repository-relative evidence paths, explicit critical issue disposition and five scores from 0 to 10. Use the following JSON shape, replacing all placeholders with reviewed values.

```json
{
  "revision": "<tested SHA>",
  "reviewer": "<reviewer>",
  "evidence": ["docs/certification/<report>.md"],
  "critical_open": true,
  "physical_verified": false,
  "independent_validation": false,
  "scores": {"functionality": null, "correctness": null, "performance": null, "usability": null, "verification": null}
}
```

Default weights in that order are 25/25/20/20/10. Radar science and storm analysis use 15/40/10/10/25 and require independent validation. Platform, accessibility, battery and alert records require physical verification. These are proposed review weights. The script checks completeness and arithmetic. Human reviewers must inspect evidence and justify each score. Compare unrounded category scores against 9.2, with stretch targets of 9.5 for archive and 10 for value. No averaging across categories.

See [measured Moore playback results and reproduction steps](../../docs/certification/station-integration/README.md).

See [forecast behavior and validation](../../docs/certification/station-integration/forecast.md) for provider fallback, point selection, model loading and remaining phone checks.

# Point forecast on a phone

Base: `f12f5a78822d25b6d96e318d3fadb9c29f5af8ed` (`integration/station-watch`).

Everything here ran on the desktop build with the phone layout forced (`HOOKECHO_PHONE=1`), software
Vulkan, and a local server in place of every feed. **No phone was used.** TalkBack was not run: what
was checked is the accessibility tree it would be given.

## What was wrong, and what it does now

| Before | Now |
|---|---|
| `/points` was asked twice on every open (6 requests) | Once (5): place, stations, forecast, hourly, report |
| Nothing was shown until the slow half of the forecast came | Daily or hourly is shown as soon as it arrives |
| Hourly cards were printed over each other on one line; weekly text and a card ran off a 390-point screen | Cards and days wrap; no text cut off at 390, 320 or landscape |
| A drag that began on the row of hours did not move the page | Up and down moves the page; sideways moves the row |
| An old report was shown as the present weather | "Out of date: KOUN last reported 15 h ago", first and in amber |
| A failed refresh threw the forecast away and printed the address asked, tapped place included | The forecast stays, with "Could not update. National Weather Service: HTTP 503 … This one came in 40 min ago." |
| Where the weather service failed, Open-Meteo stood in without a word | The page says why |
| Periods already over stayed on the page past midnight | They go |
| A place whose zone is not in the app read as if in local time | "UTC (this place's local time is not in this app)", and sunrise and sunset for its own day |
| After Back, model files went on being fetched (4 more requests in the test) | They stop (0 more) |
| Buttons were 21 points high; charts had no name for a screen reader | 44 points; each chart and hour reads as one sentence |

A forecast on screen for more than 15 minutes is renewed by itself. Model lines and GEFS are not, on a
phone or in battery saver: they say how old they are and offer "Read the newest runs".

The changes are in `ui/forecast_window.rs`, `app/point_forecast.rs`, `app/point_models.rs`. The place is
looked up once, and the two halves come separately, because of small changes in
`wxdata/src/{forecast,obs,openmeteo}.rs`; `app.rs` and `app/construct.rs` have one field each.
`app/phone_rig_tests.rs` is a phone-shaped test rig (touch, Back, rotation, accessibility tree,
screenshots); `app/forecast_phone_tests.rs` holds the scenarios.

## Requests

| Step | Requests | To model files | Data |
|---|---:|---:|---:|
| Ordinary open | 5 | **0** | – |
| Then "Load GEFS ensemble guidance" | 53 | 53 | 5.3 MB |
| Then "Compare forecast models" (HRRR, NAM nest, GFS, ECMWF; two days) | 242 | 242 | 123.9 MB |

The last two are one run on 2026-12-25 against the real public files, relayed and counted. They change
with the hour and with what has been published; one of the four models (NAM nest) answered 404, so a full
comparison is larger. The page now says "over 100 MB" beside the button. It does not say so for GEFS.

## Scenarios

| Scenario | Result |
|---|---|
| Portrait 390×844, split 320×480, landscape 844×390; °F and °C | Every part is reachable, nothing is cut off at the side, the other unit appears nowhere |
| Tap A, B, cached A, then B's answer arrives | A stays; no request; B is right when opened again |
| Slow hourly grid | Daily is up at once; hourly joins it |
| Refresh with one half out, with both offices out; first open with both out | Last forecast kept, dated; otherwise the reason and "Retry" |
| Report hours old | Marked out of date |
| Midnight | Finished hours and periods go; the day is named on the first card and after midnight |
| Clocks forward and back | 1 AM → 3 AM; 1 AM CDT, 1 AM CST |
| Tokyo (zone not in the app) | UTC, and says so |
| Screen reader and Back | Charts, hours, Refresh and Retry are named; Back closes and stops model fetches |

![Before](before.jpg)
![Portrait and split screen](portrait-split.jpg)
![Landscape](landscape.jpg)
![Slow, failed refresh, outage, failed models](failures.jpg)
![Midnight, clocks forward, clocks back](clock.jpg)

## Tests

Each GPU test needs its own process:

```sh
for t in fits_three_screens late_answers_stay_out survives_its_providers tells_the_time by_ear_and_back; do
  HOOKECHO_PHONE=1 cargo test -p hookecho --lib gpu_forecast_$t -- --ignored --nocapture
done
cargo test -p hookecho -p wxdata --lib forecast
# real files; the variable is an HTTP proxy that reaches the public hosts
HOOKECHO_PHONE=1 HOOKECHO_UPSTREAM=$HTTPS_PROXY \
  cargo test -p hookecho --lib gpu_forecast_requests_with_real_models -- --ignored --nocapture
```

## Not verified: needs a phone

- TalkBack itself: reading order as spoken, swipe order, and whether focus stays put when a forecast renews.
- Touch feel: fling after a drag that began on the row of hours (the page follows the finger but does not coast).
- The system font size setting, a cutout or gesture bar on a real screen, and a real split-screen resize.
- The app being put to sleep mid-request, and a change from Wi-Fi to mobile data.
- Frame rate and battery use.

A place outside the United States still shows UTC: the app carries no zone list for the world, and adding
one was out of scope.

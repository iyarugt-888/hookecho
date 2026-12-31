# Android Auto: off-car evidence

Commit: the commit that adds this file (built on `20281a5e`). Platform: Linux container, JDK 17,
AGP 8.5.2, `androidx.car.app:app:1.7.0`, Paparazzi 1.3.4 (layoutlib, API 35). No car, no Desktop
Head Unit, no phone.

## What was checked here

| Check | Result |
| --- | --- |
| `./gradlew testReleaseUnitTest` (app, wear, lite, auto) | pass: app 4, wear 11, auto 15 |
| `:wear:verifyPaparazziRelease` after moving the shared core to `:lite` | pass (the map snapshot's clock is now fixed in the test; before, its caption and clock followed the wall clock) |
| `:app:assembleRelease` | the phone APK holds `lib/arm64-v8a/libhookecho_lite.so` and `assets/nexrad-sites.json`; its merged manifest declares `HookEchoCarAppService` with `androidx.car.app.category.WEATHER`, `MAP_TEMPLATES`, `ACCESS_SURFACE`, `minCarApiLevel` and the `automotive_app_desc` resource |
| Templates | built by `CarTemplates` from real data and accepted by the library's constraint checks: map template with pan, zoom ±, recentre; pane with the reading, status and alerts rows; the older-host pane; the alerts list (six rows, five Severe warnings first) and detail; the site picker |
| Map surface | painted at 800 × 480 from a real KATX N0B scan (2026-12-09 21:01:33Z) over real USGS tiles |

![Car map surface](car-map-800x480.jpg)

The image above is the surface only. The host draws the readings pane and the buttons over it on a
real car screen. The pane's content is checked as data in `CarScreenTest`, not as an image,
because no host is available here to draw it.

## Still open

- A run in the Desktop Head Unit (`desktop-head-unit` from the SDK's extras, with a phone
  running Android Auto in developer mode). Check: the app appears under weather, the map takes
  gestures, the pane and alerts follow the limits while "driving", and the location request opens
  on the phone.
- A run in a real car.
- Play's weather-category review. Weather apps with map templates have been in beta. The
  manifest and templates follow the library, but Play has not reviewed this app.

## 2026-12: freshness and failure states

`CarLogicTest` and `CarScreenTest` now also hold these, still without a car or a head unit: a
failed alert check is not "checking" or "no alerts"; an ended alert leaves the list on time; an old
position is named as old; old storm tracks are dropped; every refresh of the radar pane and of an
alert keeps its row titles, which is what the library documents as a refresh rather than one of the
five steps a host allows; the location request is a parked-only action.

Not checked: that a real host counts the refreshes that way, how long the first fix takes in a
car, and whether the phone lets the car screen read a fresh position while it is locked.

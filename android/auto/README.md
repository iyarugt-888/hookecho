# HookEcho for Android Auto

A weather-category car app (`androidx.car.app` 1.7, category `androidx.car.app.category.WEATHER`)
that ships inside the phone app: `:app` depends on this library, so installing HookEcho on the
phone is all a driver does. It is built from the Car App Library's templates, not a phone screen
projected into the car, so the car's host draws the buttons and lists and enforces the
driving-distraction limits. No account, no Play Services, no HookEcho server: the car reads the
same public sources as the watch.

| Surface | What it shows |
| --- | --- |
| **Radar map** (car API 7+, `MapWithContentTemplate`) | The newest NEXRAD Level 3 scan of the nearest site (or the one chosen) over a dimmed USGS topo map, centred in the part of the screen the host leaves free: the car (blue dot) with its 15 km circle, the radar's tracked storm cells (magenta) with their dashed forecast tracks and its rotation detections (red triangle: TVS; yellow ring: mesocyclone), the radar site, a scale bar and the scan time. Drag to pan, pinch or the ± buttons to zoom, ◎ to recentre and follow the car again. The host's pan button is there too |
| **Readings pane** | "41 dBZ within 15 km" (or kt for velocity), "KATX Seattle · Reflectivity · 3 min old" (with "radar may be down" past 15 min), the number of NWS alerts with the most severe first (when a check fails: how long ago the last one worked, or that none has), and a tornado vortex signature within 40 km ("Tornado vortex signature 11 km N") or, when a storm cell's forecast track passes within 10 km of the car, "Storm T3 reaches you in about 30 min, moving NE 38 kt". **Alerts** (red when a Severe or Extreme alert is active) and the next product (**Velocity**, **Correlation**, **Reflectivity**) |
| **Alerts** | Active NWS alerts for the car's position from api.weather.gov, Extreme → Minor, warnings before watches and advisories, sooner-ending first; each opens what, where, how long and what to do |
| **Radar site** | Nearest (follows the car) or one of the five closest sites |
| **Older hosts** (car API < 7) | The same pane without the map |

It refreshes every two minutes while HookEcho is on the car's screen, its alert lists included. The
position comes through `LocationManager`: the last known one if under a minute old, else a fresh
one is asked for. A position older than ten minutes is called old, and the alerts are said to be
for where you were. With location off the map shows the site and a **Location** button asks on the
phone, while parked.

After a failed check the last alerts stay for as long as they run and the car is within 10 km of
where they were checked. A failed check is never shown as "no alerts". Storm tracks older than 15
minutes are dropped.

## Code

- `CarModel.kt`: the screen's state and its text, and the gestures (pan, pinch about a point,
  zoom, recentre), free of the Car App Library so the JVM tests cover it.
- `CarAlerts.kt`: NWS GeoJSON → ranked alerts; junk gives an empty list.
- `CarTemplates.kt`: every template, built from a model, so a test checks what the host receives.
- `CarMapPainter.kt` / `CarMapSurface.kt`: the surface: painting, and the thread that rasterises
  the radar at half resolution and draws.
- `RadarScreen.kt`, `HookEchoCarAppService.kt`: the screens, refresh loop and host validation
  (any host for a debuggable build, the library's allowlist for release).

The radar fetch, Rust raster, map maths, sites and basemap come from [`../lite`](../lite), shared
with the watch.

## Tests

`./gradlew :auto:testReleaseUnitTest` (CI runs every module's):

- `CarLogicTest`: real NWS alerts for Washington from 2026-12-09 (12 alerts) ranked; junk and
  test-status alerts dropped; remaining time; the alert URL keeps a decimal point under a German
  locale; reading and status text; pan, pinch-about-a-point, zoom clamp and recentre; centring
  in the visible area; scale bar distances.
- `CarScreenTest` (Paparazzi, layoutlib): the real templates as the host would get them. The Car
  App Library's own constraint checks run while they are built, which is how two over-limit
  action strips were caught. It also paints the map surface at the Desktop Head Unit's default
  800 × 480 from a real KATX scan (2026-12-09 21:01:33Z, rasterised by the Rust code) over real
  USGS tiles.

Not yet run: the app in a car or in the Desktop Head Unit. The DHU needs a phone running Android
Auto on USB or Wi-Fi, and this container has neither. See
[`docs/certification/android-auto`](../../docs/certification/android-auto/README.md).

# HookEcho for Wear OS

A standalone watch app for Wear OS 3 and later, built for large round watches such as the Pixel
Watch (Pixel Watch 4 ships in 41 mm and 45 mm; the layouts are drawn and checked at 456 × 456 px,
the large size). It needs no phone app, no Play Services and no account. It fetches NEXRAD Level 3
super-res reflectivity (N0B), velocity (N0G) or correlation coefficient (N0C) and the NST storm-tracking product from the public
Unidata bucket, the same source as
the [lite page](../../web/lite/), and USGS basemap tiles. To ask which
warnings cover you it sends your place to the National Weather Service: see [Your location](#your-location).

The radar pixels come from the same Rust code as the lite page:
[`crates/hookecho-lite`](../../crates/hookecho-lite) (`raster.rs`). It is loaded as
`libhookecho_lite.so` through JNI (`android.rs` ↔ `LiteRaster.kt` in [`../lite`](../lite), the core the watch shares with [Android Auto](../auto/README.md)), so the colours come from the
same `.pal` tables as the desktop and phone app. The screens are Compose for Wear OS.

## What it does

| Surface | What it shows | How to use it |
| --- | --- | --- |
| **Map** (app) | The newest 4–10 scans of the chosen site, looping over a dimmed topo map, plus the site (white dot), your position (blue dot), NWS warning polygons in the NWS's colours, the radar's tracked storm cells (magenta dots) with their dashed 15–60 minute forecast tracks, rotation detections from its NMD product (a red triangle for a tornado vortex signature, a yellow ring for a mesocyclone), and the scan time and age | **Drag** to pan, **turn the crown** to zoom, **double tap** to zoom in, **tap** a storm cell for its id, heading and speed and whether its track reaches you (`Storm T3 · moving NE 38 kt` / `Near you in about 30 min`), or anywhere else to read the gate under your finger (`37.5 dBZ`, `-39 kt inbound`, `CC 0.97`, `Range folded`, `Below threshold`, `No data`, plus the radar and scan time, and how far and which way it is from you: `KATX 5:27 pm · 36 km E of you`; a mark from the phone says it is experimental, and which scan it is from), **long-press** to set your location there. **Pause/play** pauses the loop, the **warning triangle** with a count (shown when alerts are in force; filled in the alert's colour when one covers you) opens the alerts, and the **sliders** open the settings. Tap the caption to turn the crown between zoom and scans. The crown press leaves. Swipe-to-close is off on the map because a drag pans |
| **Now** (dashboard) | Any warning at your location, conditions, when rain comes, NWS alerts, the nearest tracked storm, the background HRRR graphs and the phone link. All from what the watch already holds, with its age. **Now, Radar, Alerts, Tools** across the top lead to everything else | Tap a card for its screen. **Edit dashboard**, at the end, hides and orders the cards |
| **Settings** | Quick moves, then a page each for Radar, Map, Location, Alerts, Phone companion, Tiles & faces, App (accent, closer rows, reduce motion) and Updates. Product (reflectivity / velocity / correlation coefficient; the tile and complication stay on reflectivity while CC is chosen, since CC has no "strongest echo"), site (nearest, or pick one from the 30 nearest), loop on/off, frames (4/6/10), loop speed, radar opacity, basemap (topo / shaded relief / none), velocity unit (kt / m/s / mph), my location (Automatic / Set by hand / Off), set location to the map's centre, locate me now, warning polygons on/off, storm tracks on/off, NWS alerts, tile refresh interval, refresh now | Tap a chip to change it; **turn the crown** or swipe up to scroll; swipe right to go back |
| **Alerts** | NWS alerts in force at your location first (from the point query, so zone-based ones count), then the rest of the site's state, most serious first, with time left; tap one for the full text and instructions | Crown or swipe to scroll; swipe right to go back |
| **Radar tile** | The newest scan around you over the map, the most serious NWS alert at your location (`⚠ Tornado Warning`), a tornado vortex signature within 40 km (`TVS 11 km N`) or else a storm cell whose forecast track reaches you (`Storm T3 in 30 min`), the strongest echo within 15 km ("38 dBZ near you") and the site, product and age | Add it from the tile picker; tap to open the map |
| **Complication** "Radar near you" | Short text: the strongest echo within 15 km (`38` / `dBZ`). Long text: the site, value and age. Small image: the radar picture | Add it to a watch face; tap to open the map |
| **Complication** "Next rain time · 24 h" | The next hour whose precipitation chance reaches your rain threshold, at the Today point. Short text: `3 pm` or `Now`. Long text: `3 pm · 60%` and the point | Tap to open Precip |
| **Complication** "Nearest storm distance · km" | The nearest tracked storm cell to your location. Short text: `12km NW`. Long text: `12 km NW · 4:05 pm` (the scan time) and the radar | Tap to open the radar map, which draws the cells |

### Your location

*Automatic* uses the watch's own position: the last one the OS has at once,
then a fresh fix (fused, network or GPS, at most 20 s), saved so the tile has it too.
*Set by hand* uses a point you choose: long-press the map, or "Set location here" for the map's
centre (switching to it with no point yet starts from the map's centre). *Off* never uses a
position: "nearest" falls back to KTLX and the tile centres on the site. Your
place, whether the watch's own or the one you set, is sent to two others:

- The **National Weather Service** (`api.weather.gov`) gets it to four decimals, about 10 m, to
  answer which alerts cover it. That happens while the app is open and at each
  background refresh, except on *Automatic* once the last position is 15 minutes old: then nothing
  is sent, and no warning can be notified.
- **Your own phone** gets the point of a forecast you ask it for, and asks the forecast service.

The map squares and radar site the watch downloads also show roughly where you are looking. *Off*
stops the first. HookEcho runs no server that any of this reaches.

The tile and complication read a snapshot that a WorkManager job writes every 15, 30 or 60
minutes (your choice), and only when online. A glance at the wrist costs no network and no
decode. The map refreshes the loop every two minutes while it is open (every 15 s until the
first scans arrive, so a watch whose link is still waking does not sit blank), and the alerts
every five. While a new zoom level's map tiles load, the nearest coarser tile already held is
stretched in their place, so zooming never flashes to black.

### Rain and storm complications

Both read saved data only. Neither starts a download, wakes the phone or asks for a location fix.
Each says which of these it is showing:

| State | Next rain | Nearest storm |
| --- | --- | --- |
| Reading | `3 pm`, or `Now` when this hour qualifies. `≤3 pm` means earlier hours are missing from the forecast | `12km NW`. Under 1 km there is no direction |
| Clear | `<30%` (your threshold): at least six unbroken hours stay under it. The long text says until when | `None`: a fresh scan with no tracked cells |
| Stale | `Stale`: hourly forecast issued three or more hours ago | `Stale`: scan taken 15 or more minutes ago |
| Missing | `No data`: nothing saved, no hourly chances or too many gaps | `No data`: no saved scan, no location, or a radar over 230 km away |

- **Next rain** uses the hourly chances saved for the Today point and the rain threshold in
  settings. The chance covers any precipitation, snow included. It is a forecast for a whole hour,
  so `Now` does not mean rain is falling.
- **Nearest storm** uses your location setting and the cells the background refresh already
  fetched for the radar tile, or the phone's cells when it relays them. Each radar's newest scan
  counts. The phone sends only its 20 most severe cells, so a full list is ignored, as is an empty
  one. With storm tracks off and no phone, there is no data. `None` is not an all-clear: rain, wind
  and lightning need no tracked cell.
- At a 30 or 60 minute refresh interval the storm reading is stale much of the time. That is
  deliberate, since a cell can move 15 km in 15 minutes.
- Times are 12-hour in the watch's time zone. Distances are km, as in the rest of the app.
- Each update carries its later states, so the face can move to the next hour or to `Stale` by
  itself. A face without timeline support goes blank at that moment instead.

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
  registry, reading text, settings cycling and the snapshot record; the three location modes;
  real NWS alerts (Washington, 2026-12-10) keeping their polygon in `[lat, lon]` order, a point
  inside and outside it, and the ranking; distance-and-direction text; the coarser-tile fallback;
  real KTLX storm cells (NST, 2020-03-31, the Rust core's text from `--example storm_text`)
  parsed, the cell whose track reaches a point and when, and the storm readout;
  and a snapshot record with and without an alert.
- `FaceReadingTest.kt` covers the rain and storm complications: every state, gaps, expiry steps,
  short-text length, half-hour zones, radar range, both cell sources, the saved scan and the
  manifest entries.
- `ScreenshotTest` (Paparazzi, no emulator) renders the map, the settings, the location rows, a warning polygon, the alerts list and the
  site picker on a
  456 px round screen. The map uses a real KATX scan from 2026-12-09 17:27:21Z, rasterised by the
  Rust code with `cargo run -p hookecho-lite --example watch_frame`, over real USGS tiles.
  `./gradlew :wear:recordPaparazziRelease` writes the images.
- `crates/hookecho-lite` (`cargo test -p hookecho-lite`) covers the raster: an off-centre view, a real
  N0C scan (KTLX 2026-12-10 07:30:23Z) reading CC within 0.2–1.06, a
  real N0G product's values, folds and gaps, refusing junk, and the N0C scale and offset decoded
  from the product's own threshold halfwords (`nexrad-level3::scaled_value`).

Not yet run: the app on a physical watch or a Wear OS emulator. This container has no KVM, and
there is no watch to pair. The tile and complication have not been seen on a watch face. See
[`docs/certification/wearos`](../../docs/certification/wearos/README.md).

### Custom weather complications

On the watch go to **HookEcho → Settings → Complications → Custom A**.
Choose Presets for a starting point, or select Reading and a source. Choose
the time window, comparison, threshold and what Then and Otherwise should
display. The top row opens a preview with source details. Set the tap
destination and use **Save rule**. In the system face editor assign
**HookEcho · Custom A** to a short or long text slot. Repeat with B, C
or D. A letter has one rule across all faces using it. Installing a rule
doesn't grant the app control of the system face editor.

Examples:

* **Rain or temp** shows the chance when it reaches 40% and the same
  hour's temperature otherwise. Change the threshold or choose °C.
* **Umbrella** checks the six-hour maximum, including this hour. It
  shows “Bring ☂” above or at 50% and the actual peak below that.
* Select **Station → Gust → kt**, then **At least → 30**. Set Then to
  “Windy” and Otherwise to Value + unit. Set Tap to Radar.
* Pin a river gauge, choose **River → Pinned stage**, and enter a local
  threshold in feet. A different first pin requires reselecting the gauge.

Use the crown to select and adjust items. For arbitrary labels, templates
and typed thresholds, use the Wear OS keyboard. Choose Value + unit,
Number, Local time, Direction where offered, a phrase, or Custom text.
Templates accept `{v}` (rounded number), `{u}` (units), `{t}` (local
sample time) and `{d}` (direction where available). The comparison uses
the unrounded value. Short slots have seven characters. A longer number
with units can drop the units, so put them in the title when needed.
Long text supports more detail. The face controls its font, layout and
whether it shows titles. Conditions affect display only, never warnings
or notifications.

Rules read the existing caches. They do not schedule downloads.

| Source | Available inputs | Expiry |
| --- | --- | --- |
| Hourly | Today location's precipitation chance, air temperature and wind | 3 h from hourly issuance |
| Station | Temperature, dew point, humidity, wind, gust, wind direction, pressure and three-hour change | 90 min from station observation |
| HRRR | Products downloaded for the background forecast tile, at that tile's point | 6 h from model initialization |
| Radar | Nearest tracked storm from a covering scan, or strongest value in the radar tile's 15 km search area for its cached product | 15 min from scan |
| River | Observed stage of the first pinned gauge at setup | 2 h from observation |

An alternate reading comes from the same source, time and location, and
for HRRR the same run. A changed HRRR unit requires rechecking the
threshold. High and low windows require every hour. Missing inputs never
take the Otherwise branch. A blank or expired slot is not evidence of
safe conditions. Wear OS controls update timing and timeline support.

On a Pixel Watch, test two different slots on the same face, a repeated
slot on a second face, a custom keyboard label, crown threshold changes,
short and long layouts, the assigned tap routes, refresh on new data,
offline expiry through the next hour and loss of the pinned gauge.

#### Two conditions and first matching hour

Set **If** to a comparison to unlock **Second condition** for Hourly or
Station. Pick **And** for both tests or **Or** for either. Set the second
reading, comparison and threshold with the crown. Both readings must be
available from the same snapshot at the same valid time, even for Or.
For a maximum or minimum, the primary reading selects the hour. Switching
If to Always removes the second condition and resets a first-match window
to Current hour.

For Hourly and HRRR, **When → First match** checks six or twelve hours
including this hour. Choose **Then → Local time** to show the earliest
qualifying hour. A missing hour before a match makes the result unknown.
Later gaps do not invalidate an earlier match. Only a complete window
without a match can show Otherwise, using this hour for any values or
time in that branch.

* **Rain ≥50%** shows the first local hour with precipitation probability
  at least 50% in twelve hours. It cannot predict the exact start of rain.
* **Cold rain** checks for precipitation probability at least 50% and
  temperature at most 40°F together within six hours. This is a user
  threshold example and does not determine precipitation type.

The phone editor and its protocol are in [Custom complications from the phone](../COMPLICATION_STUDIO.md).

For a paired editor, use the canonical JSON from WeatherRule.json().
Unchanged simple rules remain v1. A First6 or First12 window or a second
condition requires v2. The optional second object has field, test, limit
and join. For example, the Cold rain preset adds
`{"field":"temp°F","test":"AtMost","limit":40,"join":"And"}`.
Join accepts And or Or. A second test cannot be Always. Read with
WeatherRule.parse() before saving. Do not downgrade a v2 rule by
discarding its second comparison. Older builds cannot read advanced slots.

#### Reading the rule timeline

Open the top preview row in a custom slot and choose **Timeline**. Turn
the crown through upcoming short values and open one to see the long
value, weather source, sample time and which condition selected it.
The time on a row is when the face can start displaying that entry.
The weather it describes can be for a later hour. The last line shows
when the cache expires. A refresh may replace these entries sooner.
A missing cache has no schedule. Wear OS and the face determine whether
future entries actually display.

Additional readings use the existing Today snapshot. No extra location,
network or background work is requested.

| Reading | Calculation and limits |
| --- | --- |
| Hourly wind from | Forecast bearing in degrees or a compass direction with the Wind from preset. Calm or absent bearings are unavailable. |
| Hourly or station wind chill | [NWS wind chill index](https://www.weather.gov/safety/cold-wind-chill-chart) with temperature at or below 50°F and wind above 3 mph. Missing inputs and out-of-range conditions give no reading. |
| Station dew point spread | Temperature minus dew point from the same report. A small spread alone does not establish fog. |
| Station temperature change | Latest temperature minus the nearest measurement to three hours earlier, within 30 minutes of the target. |
| Station gust minus wind | Gust minus sustained speed from one report. Missing gusts and negative differences give no reading. |

Station temperature differences use °C or °F increments. Gust differences
support mph, kt and m/s. The existing JSON structure is unchanged. Read
metric IDs from the watch registry and preserve unknown fields when
editing with older clients.

On a watch, compare Preview and Timeline with a saved slot across an
hour boundary. Check a first-match rule near midnight, turn the crown
back from an upcoming entry, then verify the expiry while disconnected.

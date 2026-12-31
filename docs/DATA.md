# Where the data comes from

Every feed HookEcho decodes, what it costs you, and how fresh it is. All of
it is public; nothing is proxied through a server of ours, because there isn't
one — the app talks to NOAA, the NWS and the rest directly from your machine.

"Latency" is how old the newest thing you can see already is when it arrives.
Cadence is how often a new one appears. Both are the services' numbers, not
ours, and both move around during busy weather.

## By region

Most of this is American. **There is no worldwide warning coverage**: outside the United States,
Canada and the European services named below, an empty alert list means HookEcho has no feed
there, and it says so. The same table is in the app, under Data source health, Coverage by region.

<!-- regions -->
| Layer | United States | Canada | Europe | Elsewhere | Units | Time shown | Credit |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Warnings | NWS, all states and territories | ECCC public alerts | Eleven services; MeteoAlarm's other members need a key | **none** | each service's own levels | expiry, in the radar's time zone or UTC | NWS; ECCC; EUMETNET MeteoAlarm |
| Radar sites | WSR-88D and TDWR | **none** | Germany and ten OPERA countries | Only a file you open | dBZ, m/s or kt, dB | scan time | NOAA; DWD; EUMETNET OPERA (CC BY 4.0) |
| Radar composite | MRMS | ECCC rain and snow; MRMS near the border | Germany (DWD) | IMERG satellite estimate, hours old | dBZ, mm/h | analysis time | NOAA MRMS; ECCC; DWD; NASA GIBS |
| MRMS fields | 48 states; precipitation type also in AK, HI, PR and Guam | South of about 55°N | **none** | **none** | each field's own, on its scale | analysis time | NOAA MRMS |
| Satellite | GOES-East and West | GOES, poor in the far north | **none** | GOES in the Americas, Himawari in the western Pacific | °C or reflectance | scan start | NOAA GOES; JMA Himawari; NASA GIBS |
| Lightning | GLM flashes to about 54°N; ground strikes in the 48 states | GLM flashes to about 54°N | **none** | GLM flashes in the Americas | flashes | flash time | NOAA GOES GLM; MRMS |
| Winter | Severity index and snowfall analysis in the 48 states | **none** | **none** | **none** | impact level; inches | valid period | NWS WPC; NOHRSC |
| Tropical | NHC advisories and cones | NHC advisories and cones | **none** | NHC in the Atlantic and eastern Pacific; JTWC tracks elsewhere | kt, hPa | advisory time | NHC; JTWC |
| Surface reports | Airports, buoys and personal stations | Airports and some buoys | Airports and some buoys | Airports and some buoys | °F or °C, kt, ft | report time | aviationweather.gov; NDBC |
| Aviation hazards | SIGMETs, G-AIRMETs, flight restrictions and pilot reports | Pilot reports only | Pilot reports only, few | Pilot reports only, few | flight levels, ft | valid time | aviationweather.gov; FAA |
| Rivers | NWPS gauges | **none** | **none** | **none** | ft, kcfs | reading time | NOAA NWPS |
| Air quality | AirNow monitors, with your key | Those that report to AirNow, with your key | **none** | The few that report to AirNow, with your key | U.S. AQI | hour measured | U.S. EPA AirNow and partners; preliminary |
| Forecast models | HRRR, RAP, NAM, NBM and the global models | Global models; HRRR and RAP in the south | Global models | Global models | each field's own, on its scale | run and valid time | NCEP; ECMWF; ECCC; Open-Meteo |
<!-- /regions -->

Without a key, Europe's warnings are those of Estonia, France, Latvia, Lithuania, Luxembourg, the
Netherlands, Norway, Slovenia, Sweden, Switzerland and the United Kingdom, whose feeds carry their
own outlines. `HOOKECHO_METEOALARM_KEY` adds the other members (not in a browser). When a feed
does not answer, its last warnings stay until they expire and the list says which feed is missing.

## Radar

| Feed | Source | Cadence | Latency | Key |
| --- | --- | --- | --- | --- |
| Level 2 archive | NEXRAD Archive II on AWS (`noaa-nexrad-level2`) | one volume, ~4–6 min | minutes after the volume closes | no |
| Level 2 live chunks | `unidata-nexrad-level2-chunks` on AWS | sweep by sweep, seconds | ~30 s behind the beam | no |
| Level 3 products (NST, NMD, DVL, EET, HHC) | Unidata S3 bucket | per volume | ~1–2 min | no |
| Level 3 storm structure / hail (SS, HI) | NWS `tgftp` (`sn.last`) | per volume | ~1–2 min | no |
| N0B mosaic (multi-radar stitch) | Unidata S3, six nearest sites | per volume, per site | ~1–2 min; sites disagree by a scan | no |
| TDWR (44 airport radars) | Unidata S3 Level 3 tilts (TZ0–2, TV0–2) | ~1 min | ~1–2 min | no |
| MRMS national mosaic and fields | NOAA MRMS on AWS | ~2 min | ~2–4 min | no |
| Germany | DWD Open Data | ~5 min | minutes | no |
| Belgium, Croatia, Czechia, Denmark, Iceland, Ireland, Netherlands, Poland, Romania, Slovenia | EUMETNET OPERA, OpenRadarData (CC BY 4.0) | ~5–15 min | minutes | no |
| Other ODIM_H5 radars | open a file | — | — | no |

Archive coverage runs back to **June 1991** for Level 2, and every WSR-88D plus
the 44 TDWRs are addressable.

Level III gridded products and SCIT forecast origins use the Product Description Block's
data-start clock. For supplemental elevation products this can be the surveillance elevation
start rather than the volume start. The decoder separately retains RPG generation time, or
volume end for DVL/EET (products 134/135), following [NOAA ICD 2620001, table III and notes 4–5](https://www.roc.noaa.gov/public-documents/icds/2620001AD.pdf).
Invalid source clocks stay unknown; an undated Level III grid is unavailable. Download time
and S3 naming do not replace observation time. Retaining all these clocks in shared grid
provenance and exports remains part of M1.4.

Local composite reflectivity, VIL, VIL density, echo tops, MEHS and POSH recompute for each
accepted live scan revision. While following a progressive scan, strict-current mode excludes
older azimuth rows before integrating the column, using the same source-time pass boundary as
the 2D display. Continuous mode remains the default; archived and playing frames keep all
their contributions. The Inspector's **Local radar coverage** section reports input acquisition
span, retained older rows, excluded rows, unobserved sectors and unknown input clocks. It does
not infer acquisition time from the volume label or claim a complete column from the available
tilts. The grid retains its volume/frame label separately from those acquisition times. A grid
from another scan revision or selection is unavailable until a matching result lands.
Hail refreshes use both the 0°C and −20°C levels. The shared textures still support one source
context per local product; independent pane contexts remain planned.

The standalone 3D reflectivity window carries the same policy and coverage through its
interpolated grid and selected-beam shells. Source and coverage identifies the accepted scan
revision and the source intervals of selected contributors. Layers retains the available tilts
for selection, but summarizes only policy-retained values and acquisition clocks. Superseded
workers cannot update either the grid or its metadata. A mismatched grid is hidden while the
selected frame rebuilds; failed selections offer an explicit retry.

The map's native observed sweeps retain original radial clocks and geometry, plus each decoded
cut's scan-local index and elevation number. Continuous mode keeps every recorded moment cut.
While following a partial live volume, strict-current mode chooses the newest timed cut carrying
the selected moment at each elevation and masks inferred older radial rows before normalization
or texture-limit pooling. All-untimed cuts remain unknown rather than receiving a fabricated
pass or frame-label clock. The Inspector's **Observed source coverage** reports retained/excluded
recorded radials and unknown clocks per cut. It explicitly leaves absent-radial inventory and
column completeness unestablished. Native radial counts are distinct from 2D angular bins; the
same time-gap rule can classify occluded native rows differently from their binned replacement.
Uploads and summaries follow actual scan identity, accepted revision and policy. Source-time
gap inference does not establish persistent pass identity or proven transport gaps.

Smooth map volumes and isosurfaces now retain binned contributor coverage with each cached
upload/mesh. Current partial-live builds use the selected sweep policy; archive/playback and
complete prefetch frames stay continuous. Owned product inputs and reflectivity quality masks
are prepared before evaluation, product auto-range, resampling and meshing. Geometry-only
formulas cannot refill rows excluded by the strict source mask. Existing continuous numerical
behavior, native gate clocks and cached scans remain intact.

The Inspector's **Smooth source coverage** and **Isosurface source coverage** show the accepted
frame/revision, contributing moment names, acquisition interval, mixed/excluded azimuth rows,
unobserved bins and unknown clocks. These binned counts describe the moments actually supplied,
not native-radial totals or an expected-cut inventory. Column completeness stays unestablished.
Unmatched uploads, meshes and summaries are hidden; unavailable/failed builds offer retry in
3D controls. An empty threshold surface can still have valid input coverage. Source labels never
supply replacement acquisition clocks for cached frames.

Direct MRMS field layers expose a **Data source** inspector in Layer options:
the product path, provider, GRIB valid time, and complete-response receipt time
are retained with the displayed grid. Valid-time age and receipt age are
computed separately; neither is a measurement of provider ingest latency.
Issue/run times, provider latency, and undecoded quality flags remain unknown.
MRMS fields are labeled derived analyses. Failed refreshes retain the prior
grid's timestamps, and invalid GRIB timestamps produce an error. See
[the field migration note](field-registry.md) for scope and remaining work.

The direct MRMS layers now share a 35-product catalog. Layer
fetches use its product-specific missing and no-coverage codes from the
[NOAA operational table](https://www.nssl.noaa.gov/projects/mrms/operational/tables.php),
so uncovered cells are absent rather than sampled as a measurement. The
precipitation-type value `0` remains the valid “no precipitation” class. Layer
search accepts source names (`NOAA MRMS`), units (`mm/hr`), and aliases such as
`NLDN` or `hydrology`. The source inspector also shows native product units and
value kind. Product paths and selectable rotation/lightning/hail windows retain
their existing mappings. National 18/30/50/60-dBZ echo-top layers use the NOAA
`EchoTop_*_00.50` grids in km MSL; their legend uses km MSL rather than the kft
scale of the separate local and Level III echo-top layers. The Satellite tab
and layer options can switch the active pane among those thresholds.
Five isothermal reflectivity products sample the environmental 0, -5, -10, -15 and -20°C levels;
they retain dBZ units and the configured reflectivity palette. The same controls let the active
pane switch levels without changing saved product IDs.
Rotation tracks cover both the 0–2 km and 3–6 km AGL bands. Each band offers 30-minute,
1/2/4/6-hour and 24-hour accumulation windows through one compact control; the bands retain
separate layer IDs and share the same shear scale.
FLASH QPE average recurrence interval is available for 30-minute, 1/3/6/12/24-hour and maximum
windows. Its legend reports years of rainfall recurrence, which is not a direct flood forecast;
the original `flashflood` layer ID still selects the 30-minute product.

## Warnings, outlooks and reports

| Feed | Source | Cadence | Latency | Key |
| --- | --- | --- | --- | --- |
| Active alerts | `api.weather.gov/alerts/active` | polled, ~1 min | seconds after issue | no |
| Canadian alerts | ECCC GeoMet `Current-Alerts` | polled with the alerts, over Canada only | minutes | no |
| European warnings | EUMETNET MeteoAlarm | polled with the alerts, over those countries only | minutes | some (see By region) |
| Archived warning polygons | IEM `sbw.py` GeoJSON | on demand, any past instant | archival | no |
| SPC Day 1–3 outlooks | SPC static GeoJSON | per outlook issue | minutes | no |
| SPC mesoscale discussions | NWS map service | as issued | minutes | no |
| WPC excessive rainfall outlook | WPC map service | per issue | minutes | no |
| Local storm reports (live + archive) | IEM `lsr.geojson` | as filed | minutes to hours (human-filed) | no |
| Tornado climatology (1950–2022) | SPC severe-weather database CSV | annual | archival | no |
| NWS damage surveys | DAT ArcGIS Feature Server | days after the storm | days | no |
| ProbSevere v3 | NOAA/CIMSS | ~2 min | ~2–4 min | no |
| Aviation SIGMET/AIRMET | aviationweather.gov | as issued | minutes | no |
| Winter storm severity index | WPC map service | per day/issue | minutes | no |

## Observations

| Feed | Source | Cadence | Latency | Key |
| --- | --- | --- | --- | --- |
| METAR station plots | aviationweather.gov | hourly (plus specials) | minutes | no |
| Nearest-station conditions | `api.weather.gov` observations | ~hourly | minutes | no |
| NDBC buoys and coastal stations | `latest_obs.txt` | ~hourly | ~1 h | no |
| mPING precipitation type | OU/NSSL mPING API | as reported | minutes | **yes** (free) |
| PIREPs | aviationweather.gov | as filed | minutes | no |
| Hurricane-hunter HDOBs | NWS `tgftp` recon bulletins | 30 s in-storm | ~2–5 min | no |
| River flood gauges | NOAA NWPS | ~15 min–1 h | ~1 h | no |
| Air quality (AQI) | AirNow (EPA) | hourly | ~1 h | **yes** (free) |
| Personal weather stations | WeatherFlow Tempest | 1 min | seconds | **yes** (yours) |
| Personal weather stations | Weather Underground | ~5 min | minutes | **yes** (yours) |
| Storm spotter positions | Spotter Network placefile | 1 min | ~1 min | no |
| Radiosonde soundings (RAOB) | University of Wyoming | 00Z / 12Z | 1–2 h | no |
| GOES GLM lightning | GOES-East/West on AWS, netCDF-4 granules | 20 s | **~40 s** | no |
| Snowfall analysis (NOHRSC) | NOHRSC gridded GRIB2 | 4×/day (00/06/12/18Z) | ~1–3 h | no |

## Models and forecasts

| Feed | Source | Cadence | Latency | Key |
| --- | --- | --- | --- | --- |
| Forecast reflectivity (REFC): HRRR, HRRR 15-min, RAP, NAM nest, NAM 12 km | NCEP models on AWS, byte-range GRIB2 | hourly (HRRR, RAP) or 6-hourly (NAM) runs; HRRR F00–F18, F48 on 00/06/12/18Z runs | **~1–2 h** behind the run hour | no |
| HRRR fields (wind, CAPE, SRH, snow, smoke) | same | hourly runs | ~1–2 h | no |
| RAP mesoanalysis | RAP on AWS | hourly runs | ~1 h | no |
| NWS point forecast | `api.weather.gov` gridpoints | ~hourly | minutes | no |
| Point forecast outside the US | Open-Meteo (ECMWF/GFS/ICON) | hourly | minutes | no |
| Area forecast discussions | `api.weather.gov` products | per issue (~2×/day + updates) | minutes | no |
| Surface fronts | WPC `CODSUS` bulletin | ~4×/day | ~1 h | no |
| Global models (GFS, ECMWF open IFS) | `noaa-gfs-bdp-pds` on AWS; `data.ecmwf.int` | 6-hourly runs | ~3–5 h behind the run hour | no |
| Tropical cyclones (positions, cones, tracks) | NHC `CurrentStorms.json` + MapServer | per advisory (6 h, plus intermediates) | minutes | no |
| Storm surge | NHC map service | per advisory | minutes | no |

## Analysis and verification

| Feed | Source | Cadence | Latency | Key |
| --- | --- | --- | --- | --- |
| Warning verification (POD, FAR, CSI, lead time) | IEM "Cow" (`mesonet.agron.iastate.edu`) | on demand, per office and day | the report database's own lag (days) | no |
| Ionospheric electric field (PPEF) | NOAA/NCEI PPEF model | 5 min | ~1 h ahead (a forecast) | no |
| Ground electric field | a field mill you run and point the app at | yours | yours | no |

## Imagery, maps and cameras

| Feed | Source | Cadence | Latency | Key |
| --- | --- | --- | --- | --- |
| Basemap (vector and raster) | OpenMapTiles / Carto | static | — | no |
| Basemap (Mapbox styles) | Mapbox | static | — | **yes** (yours) |
| Basemap (MapTiler styles) | MapTiler | static | — | **yes** (yours) |
| FAA WeatherCams | FAA (US only, thick in Alaska) | ~10 min stills | minutes | no |
| Caltrans highway cameras | Caltrans, 12 districts | live HLS or periodic stills | seconds to minutes | no |
| Windy webcams (global) | Windy | ~10 min | minutes | **yes** (free) |
| Wildfire perimeters and incidents | WFIGS ArcGIS | daily perimeters | ~1 day | no |
| Geocoding | OpenStreetMap Nominatim | on demand | — | no |
| NOAA Weather Radio audio | third-party relays you supply | live | seconds | no |

## Things deliberately absent

- **Blitzortung lightning.** Its terms of service forbid use in an application,
  so it stays out however good the network is. GLM and the MRMS lightning
  density layer cover the gap from public sources.
- **A vendor "premium" radar API.** Everything above is a government or
  volunteer feed; there's no tier of this app that unlocks better data.
- **Any telemetry.** Nothing reports on you, your machine or your usage — there
  is no analytics endpoint and no server of ours to send one to.

  For completeness, the requests the app makes that are not feeds in this table,
  all of them optional or user-initiated: a GitHub Releases check for a newer
  version; the opt-in Anthropic digest, which sends the discussion text you
  asked to be summarized and needs your own API key; Google OAuth and Drive,
  when you turn on settings sync, into your own account's app folder; and the
  ntfy/Discord/Slack/Matrix push you configured, to the address you gave. Each
  is off unless you turn it on.

## Keys

The keyed feeds (Mapbox, MapTiler, Tempest, Weather Underground, Windy, mPING,
AirNow) are entered in Settings and live only in your own settings file. Without
them, those specific layers stay empty and say so; nothing else changes. No key
of any kind ships in this repository.

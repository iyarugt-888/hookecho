# GIS round trip: a projected, multi-layer dataset through every import

Base `19c9f48f`. Measured 2026-12-24 on Linux (4 cores, no GPU). The independent reader is GDAL
3.12.4 (pyogrio 0.13.0), with PROJ 9.8.1 (pyproj 3.8.0) for coordinates.

## The dataset

`scripts/verification/gis_roundtrip.py make` builds it from constants in the script. Three layers
near Norman, Oklahoma, in NAD83 / UTM 14N (EPSG:26914): sirens (points and one multipoint), roads
(a line and a two-part line) and districts (a polygon with a hole, and two islands). Fields are
text (accents, CJK, `&<>`), whole numbers (0, negative, 2,000,000,000) and decimals.

| File | Written by | Holds |
| --- | --- | --- |
| `layers.zip` | GDAL | three shapefiles in UTM metres, each with `.shp .shx .dbf .prj .cpg` |
| `projected.geojson` | the script | UTM metres with a legacy `crs` member |
| `reference.geojson` | PROJ | longitude, latitude; what the others are compared with |
| `layers.kml`, `layers.kmz` | the script (coordinates by PROJ) | folders, shared styles, a typed schema, ids |

Two runs of `make` gave identical bytes with these versions. The files are in
`crates/wxdata/tests/data/gis/roundtrip/`.

## Result

HookEcho reads each file and writes GeoJSON. GDAL reads that and the script compares it with the
reference. `app` goes through the app's own layer (shapes, marks, export).

| Source | Before | After | Worst vertex |
| --- | --- | --- | --- |
| GeoJSON | 9 problems | none | 0.0000 mm |
| Projected GeoJSON | 9 problems | none | 0.0846 mm |
| Zipped shapefiles | 11 problems | none | 0.0846 mm |
| KML | 67 problems, 12 features for 9 | none | 0.0000 mm |
| KMZ | 67 problems, 12 features for 9 | none | 0.0000 mm |
| Through an app layer | not measured | none | 0.0000 mm |

Full lists: [before.txt](before.txt), [after.txt](after.txt). The tolerance is 1 mm on the ground
(1e-8 degrees in the Rust test). Coordinates, axis order and CRS were already right.

## Losses fixed

- **Ids.** A GeoJSON `id`, a KML `Placemark id` and a shapefile's record number (from 0, as GDAL's
  FID) are kept and written. In a map export with several layers, an id two layers share becomes
  `<layer>/<id>`.
- **Multi-part features.** KML `MultiGeometry` and GeoJSON `GeometryCollection` were split into
  separate features on import, and every multi-part feature was split on export. Now one stays one.
- **KML fields.** `SimpleData` takes its `Schema` type. The enclosing `Folder` becomes a `folder`
  attribute.
- **KML styles.** Line, fill and icon colours, opacity and width become simplestyle attributes
  (`stroke`, `fill`, …), from inline styles, `styleUrl` and `StyleMap`.
- **Winding.** Exported polygons follow RFC 7946 (outer rings counterclockwise). Shapefile ones
  came out reversed.
- **A file's own `layer` attribute** was overwritten on export. It is kept, and HookEcho's layer
  name goes in `hookecho_layer` instead.
- **Holes** go to the smallest polygon around them, not the first.
- **`.dbf` columns** cut to the same ten-byte name are both kept (`NAME`, `NAME_1`).
- **Browser reloads.** `sites.kmz` and `sites.zip` were both remembered as `sites.geojson`, so one
  replaced the other, as did two `roads.shp` in different folders of one zip. Each has its own name
  now. Layers saved under the old names still load. Importing the same KMZ again in a browser makes
  a new layer once, because its remembered name changed.

"Colour by" now uses the colours themselves when every value is `#rrggbb`, so choosing `stroke`
shows a KML in its own colours. That is a choice: imports still open in the layer's one colour.

## Files that cannot be read whole

| Input | Now |
| --- | --- |
| A file over 512 MB (any format) | Refused by size before it is read |
| KMZ whose KML inflates past 512 MB in all | Refused |
| GeoJSON in metres with no `crs` | Refused as probably projected; it used to draw off the map |
| `.shp` cut off, with no `.dbf` to count against | Refused, with both sizes |
| KML cut off inside a placemark | Refused; it used to import the part before the cut |
| KML with no closing tag, bad coordinates or empty shapes | Imported, with a note saying how many |
| KMZ linking a file that is missing or on the web | Imported, with a note naming it |
| GeoJSON features with no geometry | Imported, with a note saying how many |
| Missing `.dbf`, `.prj`, or an unknown `.cpg` | A note, as before |

## Commands

```sh
python3 scripts/verification/gis_roundtrip.py make /tmp/fixture     # pip install pyogrio pyproj shapely
export HOOKECHO_GIS_OUT=/tmp/out
cargo test -p wxdata --test gis_roundtrip --test gis_kml --test gis_projected --test gis_census
cargo test -p hookecho --lib -- gis settings:: scenes:: bundle
python3 scripts/verification/gis_roundtrip.py check crates/wxdata/tests/data/gis/roundtrip /tmp/out
```

The other projections people hand over (UTM 60N against the antimeridian, UTM 33S, State Plane in
survey feet, CONUS Albers, Canada's Lambert, Web Mercator, and ETRS 89 / UTM 32N, which used to be
refused as an old datum), each written by GDAL and compared
with PROJ:

```sh
python3 scripts/verification/gis_roundtrip.py make-crs /tmp/in
HOOKECHO_GIS_IN=/tmp/in HOOKECHO_GIS_OUT=/tmp/crs cargo test -p wxdata --test gis_roundtrip write_
python3 scripts/verification/gis_roundtrip.py check-crs /tmp/crs
```

2026-12-31, GDAL 3.12.4 and PROJ 9.8.1: every corner within 0.5 mm (UTM 60N the worst, the others
under 0.2 mm), text and numbers kept. NAD 27 and Europe's Lambert Azimuthal (EPSG:3035) are refused
by name. The second is a gap: the EU's own statistical boundaries come in it, so export them in
longitude and latitude (EPSG:4326) first.

"Before" is the same test file and fixture copied onto the base commit.

## Not verified

- HookEcho writes GeoJSON only, so nothing was checked as a written shapefile or KML.
- Altitudes, KML icon images, `gx:` tracks and random colour modes are still dropped.
- Nothing was opened in QGIS, ArcGIS or Google Earth, and no browser reload was driven by hand:
  the restore test goes through the saved settings.
- A browser reload can change the last bit of a coordinate (about 1e-14 degrees), because the JSON
  reader is not exact there.
- The shared case schema was not changed.

# Offline maps for a chase: an area or a route

Base: `a49a6956` on `claude/kind-galileo-e7gzde`.

![Choosing a route, a cut download, complete and in use, the strip on the map with no signal](route.jpg)

## In the app

**Settings → Map → Offline maps…** (also in Settings and tools, and by search). The page says which map is on
screen now, live or saved, and that radar and warnings are always live.

1. **Save an area or a route**: a square, or points tapped on the small map with a strip 10 to 100 km wide.
   **Add its middle** does it without tapping. Choose the detail, what is shown, terrain heights, a name.
   The size, the pieces already here and the room are under it, before anything is downloaded.
2. If the map on screen may not be saved, the page says whose it is and why, and offers the OpenFreeMap map of the
   same place, with a preview. Nothing is swapped without that being said.
3. A saved area: **Use this map** / **Use the live map**, **Pause**, **Continue**, **Try again**, **Check and
   repair**, **Remove**. In use, a dashed line is its edge, hatching is a missing piece, and the credit has its
   name and date. With no signal the live vector map also falls back on saved pieces, and the page says so.

## What was wrong

The old chase pack downloaded an area of whichever style was on screen, up to thousands of tiles from
OpenStreetMap's own server, Esri, CARTO and others. That downloader is gone, its command line switch included.
Every area, route and saved case now goes through one path, which asks `map_terms` first.

## Who allows what (pages read 28 December 2026)

| Provider | Look | Save an area | Pass on | Page |
|---|---|---|---|---|
| OpenFreeMap (the vector styles) | yes | yes: 3,000 tiles, 50 MB, 4 at once, started by a person | data yes, tiles not mentioned | [terms](https://openfreemap.org/tos/) |
| Terrain Tiles on AWS | yes | yes, with credit | not used | [registry](https://registry.opendata.aws/terrain-tiles/) |
| OpenStreetMap's server | yes | forbidden | no | [policy](https://operations.osmfoundation.org/policies/tiles/) |
| MapTiler | with a key | forbidden | no | [terms](https://www.maptiler.com/terms/cloud/) |
| OpenTopoMap | yes | asks not to | no | [about](https://opentopomap.org/about) |
| CARTO, Mapbox, USGS server, OSM France, Esri, own source | yes | no permission found, so no | no | in `map_terms.rs` |

Esri's terms page could not be opened, and OSM France's has no terms; both are treated as "no".

**Worth a decision:** CARTO's page now asks for a key for its basemaps. The app shows them without one. Not
changed here.

The four-request limit is shared by every download, however many run. A download stops at the provider's size and
waits for the person to press **Continue**; it never starts the next part itself.

## Results

- `gpu_offline_route_saved_within_the_rules_and_used_with_no_signal`, on screen at phone size with 493 real
  OpenFreeMap tiles: satellite on screen and **0 requests** for it from pressing save to the end; route chosen by
  touch; connection cut at 27 of 73 pieces; resumed; used with no signal; terrain read from the saved tiles;
  live style falling back on saved pieces; removed.
- `an_area_shares_with_a_case_outlives_a_kill_and_goes_alone`: tiles a saved case already has are not asked for
  again, progress survives a kill at any tile, a nearly full device stops the download and keeps what came, and
  removing the area leaves the case's map whole.
- `only_the_vector_map_may_be_saved`: every style in the app, refused before anything is scheduled.
- A 60 km strip needs about half the tiles of the box around it in the unit test's route.
- The two on-screen tests of saved-case maps still pass.
- Live service, by command line: a 15 km area, 14 pieces, 1.5 MB, complete; `--basemap osm` refused at once.
- Workspace: 3,169 passed, 1 failed, 362 ignored (GPU, network). The failure, the new entry splitting a menu group,
  is fixed and that test passes. Clippy, web and Android checks pass.

## Limits

- Not run on a real phone, nor with a real loss of signal.
- Satellite can no longer be saved. No source was found that allows it.
- Areas are not exported. Terrain is one detail level.
- Tiles the old chase pack put in the cache are left where they are and still show; they are not counted here.
- Sizes are estimates until the download ends.

## Files

New: `map_terms.rs`, `ui/offline_areas.rs`. Changed: `map_pack.rs`, `offline_case.rs`, `offline_case/maps.rs`,
`vector_tiles.rs`, `tiles.rs`, `elevation.rs`, `app/offline_cases.rs`, `app/chase.rs`, `app/pane_saved_map.rs`,
`ui/map_picker.rs`, `headless.rs`, and small entries in the menus, settings and window lists.

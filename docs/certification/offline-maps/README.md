# Maps for saved cases

A saved archive event can carry its own map and is then drawn from it with no signal.
Base: `29103b84` on `claude/kind-galileo-e7gzde`.

![Choosing the map, a cut download, a missing piece, no service, zoomed past the saved detail, the edge, a second case](maps.jpg)

## In the app

1. Settings and tools → **Archive events** → pick an event → **Save offline**.
2. Tick **A map that works with no signal**. On the small map: **Move** then drag (phone), drag (desktop), or
   centre on the event or a radar. Choose the width (20 to 800 km), the detail (zoom 0 to 9, 11, 12 or 14), and
   radar sites, state and county lines, place names. The size, the room left for cases and the room on the device
   are under it. Without the tick it saves the scans only, as before. The choice is remembered.
3. On a saved case: **Add a map** / **Map** adds one, adds an area, changes what it shows, or
   **Removes only the map**. **Try again** or **Continue** fetches what is missing. **Export** asks whether the
   map goes along.
4. **Play** draws that map. A dashed line is its edge, hatching is a piece not downloaded, and the bar at the top
   says when the view is past the edge or has holes. Past the edge or the saved detail, the nearest coarser saved
   tile stands in.

Mesoscale discussions (outlines and times) can now be saved with the warnings and reports.

## Source and terms (read 27 December 2026)

- Tiles are [OpenFreeMap](https://openfreemap.org/tos/)'s. It permits saving areas in apps: at most 3,000 tiles and
  50 MB a download, 4 requests at once, an identifying User-Agent, each download started by the user. The app keeps
  to that (it stops a part at 42 MB so that what is under way fits); a larger map is several downloads.
- No other map is saved. A satellite or street style gives way to this one while a case with a map plays.
- Export: the data is OpenStreetMap's (ODbL) and OpenFreeMap publishes its full tile sets for download. Its terms
  do not separately mention passing on single tiles. The credit is in the file and on the map.

## Storage

`maps/<case id>.json` (version, areas, snapshot, tiles by SHA-256) beside the cases, tiles among the shared objects.
Case files are unchanged. A tile any case has is not downloaded again; removing a map or case deletes only what no
other names. The travelling file gains `map.json` and `tiles/<sha256>` after the scans; older versions skip those.

## Results

- wasm check and clippy: clean. Workspace tests: 3,131 passed, 1 failed (an icon missing from the trimmed icon font),
  343 ignored. With the icon changed, the `hookecho` library was run again: 1,742 passed, 0 failed.
- On-screen tests with real OpenFreeMap tiles and the real Moore scans, 4 of 4 passed: choose, connection lost half
  way, play the part, resume with nothing asked for twice, cold start with no service (no tile requests), a second
  case sharing the map, export, import on another installation, remove only the map; and the scan-only journey as before.
- A small area from the live service: 25 tiles, 1.9 MB, complete.
- Android library check: passed.

## Limits

- Not run on a real phone or tablet.
- The size is an estimate from sampled tiles; a dense city can be twice it.
- Up to 63 tiles that came just before the app is killed are fetched again.
- While a case with a map plays, only that map is drawn, even with a signal.
- Satellite, models and other layers are not saved. Imported GIS files stay on the device but are not exported.
- An older version of the app opening the library drops map tiles older than a day; they can be fetched again.
- Not changed, but worth a decision: the separate **chase pack** still bulk-downloads whichever map style is on
  screen, OpenStreetMap's own server included. Some of those providers do not allow that.

## Files

New: `map_pack.rs`, `offline_case/maps.rs`, `app/pane_saved_map.rs`, `ui/map_picker.rs`, `app/offline_maps_tests.rs`,
`tests/data/iem_mcd_20130520.json`. Changed: `offline_case.rs` and tests, `app/offline_cases.rs` and tests,
`ui/offline_cases.rs`, `vector_tiles.rs`, `archive_events.rs`, `wxdata/archive_mds.rs`. Small shared edits: `app.rs`,
`app/{archive_replay,draw_panes,overlay_fetch,pane_places,pane_stations}.rs`, `ui/{event_window,mod}.rs`, `lib.rs`,
`Cargo.toml` (`rustix`, already in the graph, for free disk space).

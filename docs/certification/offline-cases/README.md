# Archive events saved to this device

Base: `1b350298`. Run on this machine with software Vulkan at phone and desktop sizes. **No phone was used.**

## Where

Menu → **Archive events** → pick an event, a day and a second radar → **Save offline** → choose the second radar,
warnings and storm reports → **Start download**. Under **Saved offline** on the same page: Play, Pause, Cancel, Resume,
Try again, Export, Check, Remove, the space used and its limit, and **Open a case file…**.

![Choosing, paused, saved, playing in airplane mode, a time one radar lacks, a damaged file](offline.jpg)

## How it behaves

- A scan is the archive's Level II file: every product and tilt. Its size is the archive's own; warnings and reports
  are estimated at 80 kB an answer.
- Files are stored once by SHA-256 and named by a versioned manifest, in the app's data folder, not a cache. Cases
  share scans; removing one keeps what another uses, and says beforehand how much space it frees.
- A file counts only when whole and in place. After a pause, a lost connection or the app closing, **Resume** gets the
  rest. Three failures in a row stop the download.
- Playback uses the opened-files path with both panes linked. It never asks the network for a scan: a time a radar
  lacks says "unavailable", a damaged file says so and can be downloaded again.
- **Export** writes one `.hookcase` file, a tar any tool opens. In it: the event's name, radars, interval and view
  (rounded to about 1 km), and the files. No bookmarks, markers, zones, settings or keys.
- **Import** keeps only files the manifest names, at the size and hash it gives; paths and addresses in the file are
  not used. Damaged or missing files are counted and can be downloaded. Newer versions are refused with the reason.
- Case files of the old kind (JSON, no data) open as before.
- The limit is 5 GB on a desktop and 2 GB on Android unless changed.

## Tests

- `gpu_offline_case_saved_played_exported_and_removed`: the Moore tornado on two radars. Save, pause, restart, failures,
  retry; then with every request refused: restart, play, step into a gap, a damaged file, export, remove, import, play,
  remove while playing; then an old case file. No radar request is made during playback.
- `gpu_offline_case_on_a_desktop`: the same page in a window, with Check.
- `offline_case` unit tests (5): sharing and removal, interruption, damage, the limit, and import of cut, altered and
  hostile files.
- The addresses it builds for a scan, the warnings and the reports were asked of the live archives once: 200 each, and
  404 for a scan that does not exist.

Workspace: clippy with warnings denied and the web check exit 0; 3094 passed, 0 failed, 330 ignored (they need a GPU
or the network). Of those, the two above, four archive replays, one storm inspector run and the accessibility walk were
run and pass. The Android library checks and the app's Kotlin compiles.

## Limits

- One second radar, as in the archive browser.
- The basemap is not part of a case; offline it is whatever map this device has cached.
- Satellite, models and other layers are not saved.
- The web version has no file storage and keeps its own saved loops as before.
- Android's share sheet for an exported file compiles but was not seen on a device.
- When one radar's file is damaged, both panes hold the last set they could show, marked with its age.

New: `offline_case.rs`, `offline_case_tests.rs`, `app/offline_cases.rs`, `app/offline_cases_tests.rs`,
`ui/offline_cases.rs`, `ShareFile.kt`, two recorded IEM answers in `tests/data`. Edits: `archive_events.rs`, `case.rs`,
`dialog.rs`, `open_volume.rs`, `paths.rs`, `platform.rs`, `storage.rs`, `view.rs`, `lib.rs`, `app.rs`,
`app/{archive_replay,case,open_volume,overlay_fetch,pane_time,prefs_app,strict_playback}.rs`,
`ui/{event_window,mod,settings_window}.rs`, `wxdata/{archive_inventory,archive_warnings,lsr}.rs`, `update_paths.xml`,
and three test files.

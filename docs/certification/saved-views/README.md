# Saved views and briefings

Base: `fd2ada3c`. Checked on the desktop build in the phone (390×844) and desktop layouts, software Vulkan, over
KTLX and KINX scans of 2013-05-20. **No phone was used, and no real share sheet or save dialog was opened.**

Before, a workspace was saved under a number and listed in Settings as a name to edit or delete.

## Where

The menu behind the logo → **Saved views and briefings** (desktop: **Tools → Saved views and briefings**, or Share).

- **Save the layout** keeps panes, layers, products and windows, and opens on live weather.
- **Save a snapshot** also keeps each layer's source time, model run, units and legend, the picked storm, drawings and,
  if ticked, your bookmarks. It opens on those scans and runs.
- **Open**, or **Change** for name, note, Duplicate, Move up, Move down and Delete. Delete has **Undo** until the next
  delete or until the app closes.
- **Start with** picks the view the app opens on.
- After a snapshot opens, a strip says what is as saved, and names each layer that is not available or is of another
  time or run.
- **Briefing**: add snapshots, order them, give each a heading and a note. **Leave out where it is** drops radar names,
  local times, saved names and pictures; a picture can be allowed scene by scene.
- **Preview** shows all that will leave the device. **Save as HTML** (Android: **Share**) writes it, with **Cancel**.
  **Only the words** shares or copies the text.

![Phone: list; change; a missing run and case; briefing; preview; preview without the place](phone.jpg)
![Desktop: a two-radar snapshot opened again](desk.jpg)
![The exported file in a browser, offline](briefing.jpg)

## How it is kept

- Each workspace gets one extra object, `card`. Older workspaces get an id and are layouts. Older builds keep the
  object without reading it. A card from a newer build that cannot be read is left as written.
- Pictures are files beside the settings (in a browser, the page's storage), taken with the map alone on screen. Your
  places, alert areas, position, shared positions and recorded drive are taken off the map first.
- A snapshot taken in a case saved offline keeps that case's id, not its scans. If the case is gone it says so and
  looks in the archive.
- "Latest run" is stored as the run that was shown.
- The HTML has no script, a policy that allows no loading, and every typed word escaped. It is written beside the
  target and renamed, so stopping it leaves the old file.

## Tests

- `gpu_views_saved_reopened_and_briefed_on_a_phone`: old workspaces taken over; a snapshot whose picture is the same
  with and without a saved place; rename, duplicate, reorder, delete, undo; reopened from live at the same scan; a
  model run and a case that are gone; two exports; the startup choice.
- `gpu_views_link_to_a_case_saved_offline`: opened with every feed failing, on the case's own scans.
- `gpu_views_on_a_desktop`: two radars and a picked storm, saved and reopened.
- Both exports were opened in Chromium offline with scripts off: no request but the file itself, no console message,
  nothing wider than the window at 390 and 1000 pixels.
- Unit tests: the old format and a newer card, copies, comparison, escaping, redaction, a stopped export, picture
  size, pinned runs.

Results: the three GPU tests above pass, as do `gpu_a11y_every_stop…`, `gpu_archive_event_from_the_browser_and_back` and
`gpu_observe_phone_through_sunset`. Workspace: 3152 passed, 0 failed, 352 ignored. The web check, clippy and the Android
library check exit 0. The one-line Kotlin change was not compiled.

## Limits

- The missing forecast in the test is a record put in by hand, not a real run that expired.
- A pane has one run setting. If its model layers were of different runs, only one is pinned; the strip names the rest.
- Layers without a grid (storm reports, stations, placefiles and so on) come back on, but their times are not recorded.
- Leaving out the place does not change what you typed. The time and the radar tilt stay in.
- Pictures are not in a settings export, nor on other synced devices.
- A picture is of the map as the window shows it, so a phone's is tall.

New: `library.rs`, `briefing.rs`, `app/view_library.rs`, `app/view_library_ui.rs`, `app/view_library_tests.rs`. Small
edits: `settings.rs`, `lib.rs`, `app.rs`, `app/{construct,figure,sharing,floating_windows,actions,palette_apply,
archive_replay,observe_ui,observe_tests,phone_rig_tests}.rs`, `app/chrome/{state,registry}.rs`,
`app/chrome/dock/{menus,app_bar}.rs`, `ui/settings_window.rs`, `ShareFile.kt` (shares HTML as HTML).

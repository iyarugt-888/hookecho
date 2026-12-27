# Archive events: find, replay, go back

Base: `9f900697`. Checked on the desktop build, phone and desktop layouts, software Vulkan, with recorded scans of
2013-05-20 (KTLX and KINX) from a local server. **No phone was used.** The real archive was asked for two day
listings to check their form (323 scans for KTLX, one page).

## Where

- Phone: the menu behind the logo → **Archive events**; the map tools' panel → Archive; the timeline's calendar →
  "Browse archive events…".
- Desktop: the same calendar button, the tools menu and the palette (**Event Library**, which this extends).

Pick a radar by name, city or place, and a day in the radar's own clock or UTC. The strip shows how many scans there
are when, and hatches where there are none. Drag an interval, choose the time to open at, add a second radar and how
far apart the two may be. The nearest set and the size of the whole interval are shown before anything is
downloaded. **Open replay** plays it; **Bookmark it** keeps it under a name; Recent resumes at the scan last shown.

While a replay is up an amber bar says ARCHIVE, the time with its year, what each radar has (exact, nearest and by
how much, or unavailable) and **Return to live**, which puts back the panes, products, camera and windows from before.
A warning issued meanwhile says "Live now".

![The browser; both radars; a gap in the second, with a live warning; resuming](archive.jpg)

## How it behaves

- Listings: two at a time, stopped when nothing wants them; a finished day is kept on the device; a failed one is
  never shown as an empty day, and is tried again.
- Scans come through the existing strict playback: a few ahead in the direction of play, a jump first.
- An interval over midnight is one axis. A local day is 23 or 25 hours at a clock change; a time that comes twice
  offers both, one that never comes says so.
- Closing the app during a replay keeps the way back: the next start is the live view, with the replay in Recent.
- Files opened from the device replay the same way, with nothing asked of the archive.

## A constrained link

One shared link, nothing cached, software rendering, one run each. The first picture needs whole files of about
9 MB a radar.

| Link | Radars | First picture | Bytes by then |
|---|---|---|---|
| 1.25 MB/s | KTLX | 7.5 s | 9.1 MB |
| 1.25 MB/s | KTLX + KINX | 13.6 s | 16.7 MB |
| 5 MB/s | KTLX + KINX | 3.9 s | 18.6 MB |

## Tests

`gpu_archive_event_from_the_browser_and_back` (open, step on, reverse, gap, bookmark, return, resume),
`gpu_archive_listing_fails_waits_and_comes_back`, `gpu_archive_first_frame_on_a_slow_link`,
`gpu_archive_replays_opened_files` and `gpu_archive_on_a_desktop`, each in its own process; unit tests for listings,
clocks, matching and the timeline's window.

Workspace: clippy with warnings denied and the web check exit 0; 3083 passed, 0 failed, 326 ignored (they need a GPU
or the network). Of those, the five above, two `gpu_a11y_*` and four `gpu_strict_*` were run and pass.

Changed: `wxdata/archive_inventory.rs`, `archive_events.rs`, `app/archive_replay.rs`, `app/phone_archive_tests.rs`
(new); `ui/event_window.rs` (rewritten), `timeline.rs`, `settings.rs`. Small edits elsewhere: `app.rs`,
`construct.rs`, `floating_windows.rs`, `pane_sync.rs`, `pane_time.rs`, `strict_playback.rs`, `chips.rs`,
`scrubber.rs`, `dock/{phone,phone_tray,phone_transport,timeline}.rs`, `ui/drawer.rs`, `objcache.rs`, `net.rs`,
`phone_rig_tests.rs`, `Phosphor-subset.ttf`.

## Limits

- Level II WSR-88D scans only, and two radars at most.
- A scan is a whole file; the picture does not start from part of one.
- Older files carry no VCP or product list in the listing, so the strip shows when, not what.
- In a browser the listing goes through the site's proxy; that path was compiled, not run against it.
- Finding a place uses the app's existing place search, which needs the network.

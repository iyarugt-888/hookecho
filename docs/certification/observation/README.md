# Radar, satellite and lightning on one clock

Base: `6a36b48e`. Checked on the desktop build in the phone (390×844) and desktop layouts, software Vulkan.
**No phone was used.**

## Where

- Phone: the menu behind the logo → **Radar, satellite and lightning**. Desktop: **Analysis**, or the palette.
- The card at the bottom plays and steps every layer. Its strip shows the hour's radar scans, satellite scans and the
  stretch of lightning read; drag it to move the clock. **Live** returns; × puts the earlier panes back.
- The slider button opens the rest: side by side, divider, one map or three (radar, visible, infrared); day or night,
  visible or infrared; opacity; whose scans to step by; the match (5 to 60 min); GOES-East or West and the sector;
  lightning; one time for every pane; a table of each layer at the pointer, the pinned point or the middle of the map;
  and **Save this view**, with the saved ones beside it. They are ordinary workspaces, so the Workspaces menu has them.

![Phone: side by side, divider, controls, after sunset, no visible scan, one map, live](phone.jpg)
![Desktop: visible and infrared from the one-minute sector](desk.jpg)

## How it behaves

- **Nothing outside the match is drawn.** The map then says "no scan within 10 min, nearest 7:32 PM".
- Each label has the scan's own time (the middle of the scan) and its distance from the clock, or its age when live.
  Live imagery four scans late says "stopped".
- "Day or night" goes by the sun at the middle of the map at the time shown: visible above 8°, infrared below.
- Lightning gives the count on the map and the exact time read, with missing files counted.
- The radar's first scan loads before anything else is asked for. Playback waits up to 8 s for a scan. It reads two
  scans ahead, one on a phone, where decoded imagery is kept to 32 MB. A failed list is asked for again after 30 s,
  then at longer intervals up to 5 min; lightning up to 4 times.
- With "one time" off, each pane keeps its own.
- A shared picture and the broadcast caption name the imagery and lightning on screen with their times.

Fixed on the way: archived lightning from before April 2025 (GOES-East) or 2023 (GOES-West) was asked of the satellite
flying today, which has none of it. The divider between two panes now uses the whole map.

## Tests

All with real files: KTLX, GOES-16 and GLM over Oklahoma, 7 May 2024, 00:00–00:51 UTC.

- `gpu_observe_phone_through_sunset`: a satellite file that is late and then damaged while the radar is up, side by
  side, divider, the change to infrared, a time with no visible scan, one map, save, close, reopen.
- `gpu_observe_desk_sector_play_and_panes`: three maps, the one-minute sector and back, playback, panes on their own
  time, another tool taking over the panes.
- `live_observe_now` (27 December 2026, the public stores): visible 5 min old, 8 lightning files with none missing,
  one scan back and live again.
- Unit tests: choice of band by the sun, stepping, the strip, wording, saved views, lightning coverage.

Results: web check and clippy exit 0; 3138 passed, 0 failed, 346 ignored (they need a GPU or the network). Of those,
the three above, the accessibility walk and the two linked-radar replays were run and pass. The Android library checks;
no app package was built.

## Limits

- GLM only. It sees total lightning optically and does not tell ground strikes apart.
- Going live reads the newest two minutes of lightning first; the window grows as files come.
- A radar scan is drawn whatever its distance from the clock, with that distance on its label.
- The imagery opacity and the match are the app's own settings, so other views use them too.
- The browser downloads ahead but does not decode ahead.

New: `app/observe.rs`, `app/observe_ui.rs`, `app/observe_tests.rs`. Changed: `wxdata/{glm,goes_abi}.rs`; small edits in
`app.rs`, `settings.rs`, `app/{actions,construct,draw_panes,fetch_schedule,floating_windows,goes_context,overlay_fetch,
overlay_poll,palette_apply,pane_legends,pane_overlays,pane_swipe,pane_time,sharing,workspace_apply}.rs`,
`app/chrome/{broadcast,registry}.rs`, `app/chrome/dock/menus.rs`, `app/phone_rig_tests.rs`.

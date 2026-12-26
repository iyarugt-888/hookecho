# Station phone: labels, order, and doing without gestures

Assignment 15. Base `742a8d1c`, a descendant of `f12f5a78` (`integration/station-watch`).
Checked in the repository's phone harness: the app's own frames on a software GPU, read through
the accessibility tree and driven by its actions, by keys, and by a synthetic finger.
**No phone, no TalkBack and no Switch Access was used.** See the end.

## Before and after

| | Before | After |
|---|---|---|
| Screen reader on Android | eframe builds a tree and nothing receives it: one unnamed view | the tree goes to Android (`ui/reader.rs`); compiled only, see below |
| Map | no name | "Map. KTLX, product, scan time. Press for what is at its middle" |
| Notices | no name, an icon-font glyph read out | named, polite, read once |
| New warning banner | plain labels, on top of the search and bell buttons | one alert node, assertive, below the bar |
| Alert row | event and time | also emergency, hazards, area |
| Bell | a red badge for the worst | also "one or more the most severe" |
| Mute, pin, more | no name, or no state | named, with their state |
| Both timelines | not sliders, or no name | sliders: "2:40 PM, frame 11 of 12", one step is one frame |
| Two buttons named "Map tools" | yes | "Show the map tools" / "What a press on the map does: ..." |
| Playback controls | gone after 3 s, under a switch as well | wait while a key, switch or reader is in use; 3 s for a finger as before |
| Panel at full height | drag only | press the handle: taller, shorter |
| Map pan, zoom, press | drag, pinch, tap | Map tools > "Move or zoom the map"; a press by key or reader lands on the map's middle |
| Keyboard focus | nothing drawn on painted buttons, map never reached | a two-tone ring, every stop once |
| Leaving | Back left the map tools out; Escape did nothing | Back and Escape close the top thing, one at a time |
| 390 pt screen, text at 1.6 | the last button and the view chip past the right edge | inside |
| "Remove animations" | ignored | counts as the app's own reduced motion (compiled only) |

The resting row is as it was: 48 points, five controls, map tools and windows apart.
The forecast drawer and the Models panel were not edited.

![Focus, playback, moving the map, a new warning](screens.jpg)

## Order

Bottom row left to right, the open panel, the pill, the map tools, a notice, the map. That is
egui's order for Tab and Switch Access; TalkBack also sorts by place.

## What speaks by itself

Two things: a notice (waits its turn) and a new warning (cuts in). A warning sent again keeps its
node and its words, so it is not read again; the test sends it 30 times. The clock, "Stale" and
the map's scan time are read when reached and never by themselves.

## Tests

One process each, `HOOKECHO_PHONE=1`, dead proxies, a Vulkan software driver:

    HOOKECHO_PHONE=1 cargo test -p hookecho --lib gpu_a11y_every_stop_has_a_name_and_a_place -- --ignored
    ... gpu_a11y_everything_a_finger_drags_a_switch_can_press
    ... gpu_a11y_by_keyboard
    ... gpu_a11y_a_warning_cuts_in_once
    ... gpu_a11y_an_alert_row_says_all_of_it
    cargo test -p hookecho --lib a_glyph_is_never_read the_clock_is_read_as_words

The first walks eleven surfaces at eight sizes: 320, 360, 390 and 480 wide, two on their side with
different cutouts, and text at 1.3 and 1.6. It looked at 2,238 stops: none without a name, with a
glyph in it, or past the side.

## Not verified

- TalkBack, Switch Access, or any phone. The Android part compiles for `aarch64-linux-android` and
  has never run. If the view cannot be found it logs one line and the app goes on, but a fault
  inside the adapter at start-up would only show on a device. **Start it on one before release.**
- The adapter (`accesskit_android` 0.7.5) has no slider steps for TalkBack: there, the frame
  buttons are the way.
- What is behind an open menu stays reachable; egui does not hide it.
- Android's own font size is not followed. The app has its own text size, in Preferences.
- Contrast was not measured.
- Drawing on the map, drag handles and the zone tool still need a pointer.

## Files

`ui/reader.rs` (new), `ui/motion.rs`, `ui/workstation.rs`, `platform.rs`, `app/pane_input.rs`,
`app/mobile/mod.rs`, `app/construct.rs`, `app/chrome/{chips,phone_rail}.rs`,
`app/chrome/dock/{phone,phone_transport,timeline,alerts}.rs`; tests in
`app/phone_a11y_tests.rs`, `app/phone_rig_tests.rs`.

# The phone's own map tools

Base: `0d002db5`. Checked on the desktop build with the phone layout forced, software Vulkan and no network.
**No phone, TalkBack or Switch Access was used**; the Android reader's start-up retries are unchanged.

## Where

Station → the round menu button unfolds the tools over the map, now with tilt, product and radar among them.
They fold by themselves six seconds after the last touch (not under a finger, an open menu or a screen reader),
or stay with "Keep the tools on the map open".

**⋯** at the end, or **All map tools** in the menu behind the logo, opens every tool in one panel above the
playback row: also scan back and on, live, forecast, location. Tilt and scan steps leave it open for the next
press; product, radar (starred, then nearest), display and what a press does are pages of it.

**Edit** there: drag a grip, or press a tool for up, down, "Keep on map" (two at most) and "Take out"; what is
out is listed below to add; **Reset**. Kept on the device, in the app's settings.

![At rest; unfolded; all tools; edited as a warning arrives; Layers kept on the map; 320×480 with the sheet up](tools.jpg)

## What adapts

- Columns are measured from the map left between the pill, or a new warning's banner, and its foot. A banner
  that arrives while a finger is down moves nothing until it lifts.
- With no room for the two fixed buttons, or while typing, none float; the menu behind the logo has them all.
  Before, a pulled-up sheet left no way to them.
- Notices and the error chip keep beside the round buttons; the error chip used to cover them.
- The playback row is as it was: 48 points, Play, Models one tap away.

## Keys, readers, Back

The panel keeps the focus and hides what is behind it from a reader, except a new warning, which still cuts in.
Tab and Enter work it; Alt with ↑ or ↓ moves a tool and is read out ("Layers is 2 of 11"). Back or Escape goes
page by page, then the focus returns to where it was. Map shortcuts wait while it is open: Alt+↓ would have
stepped the timeline an hour.

## Tests

`gpu_tray_is_the_users_own`, `gpu_tray_at_every_shape` (eight sizes with insets, turned and back, and 320×480) and
`gpu_tray_by_keyboard`, each in its own process, beside the existing `gpu_a11y_*`. Two unit tests: editing, and a
settings file that names tools this version does not have.

Workspace: clippy with warnings denied and the web check exit 0. Of 3071 tests 3070 passed in the full run; the
one failure was the icon font lacking five icons the tray names. It was rebuilt with `subset-icons.py` and that
test then passed on its own (the full run was not repeated). `gpu_volume_cut_on_a_phone`,
`gpu_volume_cut_without_3d_textures`, `gpu_runs_compare_in_a_few_taps` and
`gpu_runs_strip_browses_pins_reads_and_reopens` pass too, because they share the rail.

Changed: `dock/phone_tray.rs` (new), `dock/phone.rs`, `dock/mod.rs`, `chrome/mod.rs`, `chrome/chips.rs`, `app.rs`,
`mobile/mod.rs`, `settings.rs`, `ui/reader.rs`, `Phosphor-subset.ttf`, `phone_tray_tests.rs` (new),
`phone_a11y_tests.rs`, `phone_rig_tests.rs`.

## Limits

- The words for the tools are short: "Press does" is what a press on the map does.
- The tray is Station's; the other phone designs and the desktop keep their own controls.
- The soft keyboard was exercised as text focus and a shorter screen, not as a real one.

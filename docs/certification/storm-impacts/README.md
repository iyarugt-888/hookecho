# Storms against your places

Base: `89b48155`. Checked on the desktop build in the phone (390×844) and desktop layouts, software Vulkan, over
KTLX scans of 2013-05-20 and the warnings recorded that day. **No phone was used.**

## Where

The menu behind the logo → **Storm inspector** → **Places** (desktop: **Analysis → Storm inspector**).

- Press your saved places, or **Drop a point** and press the map. Eight at most. A dropped point is gone with the app
  unless you press **Save this place**.
- **Follow the nearest storms** adds up to three from the scan's storm table; **Pick on map** adds one.
- Under each place, each storm has its distance and direction, its motion, when it could reach the place or how near it
  would pass, and a line of distance over time. Press the line to open the scan there. Past the last scan it opens the
  one the estimate is from.
- The picked storm's corridor for the next hour is on the map, with a bar every 15 minutes.
- **Set the motion by hand** has a direction and a speed; **Use the observed motion** undoes it.
- **Share this summary** shows the text first. Place names, coordinates, distances and directions are left out unless
  you tick **Say which places and where**.

![Phone: places; time range; warnings that ran out; a lost storm](phone.jpg)
![Desktop: four storms against one point](desk.jpg)

## How it estimates

- Motion is end to end over at most 6 scans. Its spread is two standard errors, from how far the centres were off that
  line (1 km at least). The times and distances are the extremes over that spread.
- In a replay only the scan shown and earlier ones count. Later scans show as hollow dots.
- After a turn of more than 45° only the scans since the turn are used, and it says so.
- Nothing is estimated, and the reason given, for: fewer than 3 scans; a storm missing, lost or merged; an unsure link
  or a centre that jumped in a merge or split, until 3 scans later; over 140 km/h; motion smaller than its spread; a
  live scan over 15 minutes old.
- "Lost" is said only once the storm could no longer have come back at the scan shown.
- Official warnings are listed under each place on their own, with issue and expiry. In a replay they start with
  "Recorded:". One that ran out in the last hour stays, marked EXPIRED. No estimate makes a warning or a notification.

Archived warnings now carry their issue time.

## Tests

- `gpu_impact_on_a_phone_through_the_moore_storm`: a saved place and a dropped one; a scan opened from the line; the
  real tornado warning that ran out at 3:15 PM; motion by hand and back; a storm that dies; the summary; no banner
  raised by the replay; the choice kept and the dropped point not.
- `gpu_impact_on_a_desktop`: the nearest storms followed against one point.
- `gpu_impact_survey` prints every storm of the event. It has real splits, merges, unsure links and losses.
- Unit tests: times, distances and corridor; every reason for withholding; a turn; a motion by hand; what the summary
  leaves out.

Results: the three GPU tests above pass, as do `gpu_storm_inspected_through_an_archived_event`,
`gpu_storm_inspected_on_a_desktop` and `gpu_a11y_every_stop…`. Workspace: 3143 passed, 0 failed, 349 ignored. The web
check, clippy and the Android library check exit 0.

## Limits

- No storm in these scans turned by 45°, so that is checked on made-up tracks only.
- The storm is a circle of its 45 dBZ core. Large merged cores give early, wide ranges. Since then it is the measured
  outline: see [storm-footprints](../storm-footprints/README.md).
- The spread covers scatter in the track, not storms changing their way.
- A warning cancelled before its expiry shows as "no longer listed".

New: `storm_impact.rs`, `app/storm_impact_ui.rs`, `app/storm_impact_tests.rs`. Small edits: `app/storm_inspector.rs`,
`storm_scans.rs`, `settings.rs`, `app.rs`, `lib.rs`, `app/map_click.rs`, `app/phone_rig_tests.rs`,
`wxdata/archive_warnings.rs`.

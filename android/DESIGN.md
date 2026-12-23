# HookEcho on the phone and watch: how it looks and why

The rules the Android screens share. The desktop keeps its own (`crates/hookecho/src/ui/workstation.rs`).

## Colour has one job each

| Role | Watch (`Ink`) | Used for |
| --- | --- | --- |
| Base | black | The watch background. Off pixels on an OLED screen. |
| Surface, raised, line | `#10161D`, `#1C2630`, `#2E3B49` | Rows, cards, dividers. |
| Text, quiet | off-white, blue-gray | What it says; where and when it is from. |
| Accent | Sky, Mint, Periwinkle or Silver | One choice a person makes. Analytic marks and switches. |
| Select | amber | Only where the crown or a finger is: the focused row, the chart cursor, the scan being stepped. |
| Caution | orange | Late, cached or old data. Always with the word as well. |

Data colours are not design colours. Radar tables, NWS event colours, flood stages, model lines
and detections keep the values their sources define, and nothing decorative may use them.

## Watch

- `Design.kt` holds the roles, `HookTheme`, and the shared parts: `Plate` (dark ground behind
  text on a map), `GlyphButton` (34 dp drawn, 42 dp to touch), `ExitArc`, `Arrive`, `ListHeader`.
- Lists are `WatchList`. The focused row has the amber edge. Rows are `ValueChip`; a warning adds
  its NWS colour as a bar beside its name with `MarkedChip`.
- The crown: a list knocks once at an end. Turning on past it fills an arc and then closes the
  screen. A turn that stops short is forgotten after 0.7 s. After a screen closes the crown is
  quiet for 0.45 s, so a fast turn does not reach the screen behind.
- Charts put the value first, then its time, then the plot. A gap in the data is a gap in the line
  and in its fill. Only units that stand on zero (%, mm, in) are filled.
- The dashboard (`Dashboard.kt`) draws from stores the watch already has. It must not start a
  download, a location request or a phone request. What is missing or old says so.
- System tiles are pictures: no crown, no download when shown. `TilePanelActivity` has the crown.

## Phone

- Map chrome is Rust (`dock/phone.rs`, `dock/timeline.rs`). `Tokens::outdoors` lightens secondary
  text to at least 4.5:1 on every panel colour, on phones only.
- The pill names the site, tilt, scan time and product. The timeline repeats the time large, with
  its day and age. A live scan that is overdue is orange and says "late".
- On its side a phone has no height for a bottom sheet, so windows open beside the map and fold to
  a strip of icons.
- The connected-watch screen draws in `WatchCards.kt` from a `WatchView`; `WatchPanel.kt` does the
  messaging. Only a watch's own answer may show as connected.

## Motion

Selection 130 ms, screens 180 ms, the phone's sheet about 250 ms. All of it can be interrupted and
all of it stops with the system setting or the app's own. Radar steps from scan to scan; nothing is
drawn between two real scans.

## Times

Local and 12-hour, `4:30 pm`. UTC shows as `21:30Z` where a person has chosen it.

## Looking at it

```
cd android && ./gradlew :wear:recordPaparazziRelease     # wear/src/test/snapshots/images
HOOKECHO_PHONE=1 cargo test -p hookecho --lib gpu_phone_station_at -- --ignored
                                                         # target/ui-review/phone-*.png, live radar
```

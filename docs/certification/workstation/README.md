# Research workstation — analyst workflow evidence

Evidence for [roadmaps/research-workstation.md](../../../roadmaps/research-workstation.md)
item 3, per platform. A platform with no row has not been run.

## Pane move and swap

**Workflow:** with two or more panes, the command palette's *Move pane to the main place* puts
the active pane in the first (in a Focus layout, the large) place; *Swap pane with the next*
moves it one place on. Panes keep their radar, time, volume, 3D and GPU resources: only the
screen places are exchanged (`app::pane_layout::swap_panes`), so nothing is re-fetched or
re-uploaded and no pane can show another's textures.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed** — `app::open_volume::acceptance::gpu_pane_swap_moves_each_pane_with_its_content`: a file pane (KTLX-F, Moore 20:03:56) beside live KTLX moved to the main place and back; places swapped, each pane's site, volume and live state unchanged, and the rendered pixels of each pane moved with its rect |
| Windows desktop | — | not run |
| Browser/WASM | — | not run |
| Android device | — | not run |

![before](pane-swap-before.jpg)
![after](pane-swap-after.jpg)

Regression: `app::pane_layout::pane_rects_tests::swapping_panes_moves_their_places_not_the_panes`.

Run: `HOOKECHO_MOORE_DIR=<13 KTLX gz files of 2013-05-20> cargo test -p hookecho --lib --
--include-ignored gpu_pane_swap`.

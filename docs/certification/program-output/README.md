# Program output, scenes and loop export

Base `19c9f48f`. Measured 2026-12-24 and 25 on Linux: 4 cores, no GPU (llvmpipe through Vulkan).
Three kinds of evidence are kept apart below: through the app off screen, the real app on a virtual
display, and what needs real hardware, which was **not** tested.

## What was wrong

| Found | Now |
| --- | --- |
| **The output window shook.** Reopened where it had been left, on X11 with a window frame it jumped between two places several times a second and never stopped: each place it was reported at was asked for again | A place is asked for once, when the window opens |
| **Alt+1..9 did not switch scenes.** The product on the bare digit took the key first. After a click on Take they were also dead, because any focused button counted as typing | They switch scenes; digits alone still choose products |
| The output drew its map labels with the operator's label placer. What the operator had on screen decided which town names, and which **warning tags**, were on air | It has its own |
| Town names were drawn through the clock, date and caption | Labels stay out of those places |
| Warnings on the output were those of the operator's time, not program's | Fetched and drawn for program's own time; missing until they arrive, never another time's |
| An archive scene went on air at once: its title and clock over the last scene's scan until its own had loaded | The scene on air stays, whole, until the new one's scan is decoded. If it cannot be loaded, it is not taken |
| Taking the live scene left the archived scan under a live title | An empty map until the first live scan |
| A pane back from the archive refused the last finished volume, because it had already seen a newer unfinished one, and the live stream waits for a first volume. The map could stay empty until the radar finished another. Linked panes sent back to live had this before; emptying the map for the live scene brought it to scenes too | An empty map takes the newest volume there is |
| A scene with missing GIS layers was taken without them, silently | Refused, with their names, until "Take without them" is pressed |
| "Stale · newest scan 17m old" beside a clock three minutes old: the badge counted from the start of the last finished volume and ignored the live one on screen | It goes by the newer of the two |
| Drawing the output could change which pane the operator was in; the caption's product menu was on air | Neither |
| A window that got another size than asked, from a small display or a window manager, went unsaid | It is asked for again three times, then said beside the setting |
| **The MP4 export was 45 pictures long, its own record said 37** | 37; the record is made by reading the file back |
| An export repeated a picture for each return to the lowest tilt, and followed the operator into another pane, product or size | One picture a volume, of the pane it was started on; it stops and says so if that changes |
| Exports credited NOAA whatever the radar | The network the radar belongs to |

## Off screen, through the whole app

The output window drawn at its real size by a renderer of the test's own, over Moore, Oklahoma,
2013-05-20. No network: the proxy is dead, so what is missing really is.

| Test | Checks |
| --- | --- |
| `gpu_program_is_about_its_own_pane` | operator and program on different radars, products and times: every word, the warnings and the camera on the output are program's; panning, changing panes and closing the pane; a display lost and back; the window does not move itself |
| `gpu_take_never_mixes_two_scenes` | in every picture during Take: title, clock and scan belong together, with the scan here, not to be had, or from another radar |
| `gpu_export_is_the_scans_it_names` | the MP4 and GIF read back with ffprobe and ffmpeg: size, number of pictures, and each picture closest to the scan its record names |

Export of three scans: 1280 × 800, 37 pictures at 30 fps in the MP4, 3 in the GIF. Difference of each
encoded picture from each source picture (mean level of 255; the smallest is the match):

```text
MP4  2.7  8.1  8.9     GIF  0.3  6.6  7.2
     8.2  2.7  6.1          6.5  0.2  4.2
     8.9  6.1  2.6          7.2  4.2  0.2
```

![Program at its own time, with its own warning](program-warnings.png)

## The real app for 30 minutes, on a virtual display

`scripts/checks/output_capture.py`: Xvfb and openbox, the operator's window and the output side by
side. A script pans the map with the mouse and switches between a live scene and two archived ones
(KTLX and KINX, 2013-05-20) with Alt+1..3. ffmpeg records the output window, and every fifth second
of the recording is read back with OCR.

| | |
| --- | --- |
| Recording | 1800 s, 1920 × 1080, 18,000 pictures at 10 a second |
| Scene changes | 37, no crash |
| Pictures read | 360: in 331 the title, clock and caption agree |
| Flagged as mixed | 2, both a misread digit ("0:20" for 8:26) |
| Not fully readable by OCR | 27 |
| Longest time without a scan | 5.6 s, after taking the live scene |
| Memory | 540 MiB at the start, 1,431 after 9 minutes, 1,615 at the end |

The 29 flagged or unreadable pictures were looked at by eye. In 27 the title, radar, date and clock
agree; the other two are the empty map just after taking the live scene, which has no clock. The
caption line was outside what was looked at for the archived scenes among them. Memory was still
growing slowly at the end; a longer run was not made.

![The Tulsa scene, from the recording](capture-tulsa.png)

An earlier 30-minute run found one more fault. Twice in 11 times, going back to the live scene left
the map empty for the whole 47 s until the next scene. Every picture: [capture-read.json](capture-read.json).
This is the state of the code apart from the web files; the program was built optimised, without LTO.

These runs are what found the shaking window, the dead scene keys, the shared labels and the wrong age
badge. None of them could be seen off screen.

## Needs real hardware: not tested

- **OBS.** It is not installed here. That its window capture picks the output up, and how it handles
  the window being closed and reopened, are unverified.
- **More than one monitor**, unplugging one, fullscreen on the second, mixed scaling. Losing a display
  was only simulated, by the window being told it is smaller.
- A graphics card, a compositor, Wayland, Windows and macOS. The shaking window was seen, and its fix
  checked, with one window manager on X11 (openbox).
- Frame rate. A software renderer says nothing about it.

## Known limits

- Storm cells are not shown on an output at another time than the operator's.
- The app bar's "14m 07s behind" still counts from the start of the last finished volume.
- The mini loop window still shares the main window's label placer.

## Commands

```text
cargo test -p hookecho --lib -- scenes output_window scene_take loop_capture loopexport hotkeys labelplace stale_badge
HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 \
  HOOKECHO_MOORE_DIR=<dir> cargo test -p hookecho --lib <one gpu test above> -- --ignored --nocapture
python3 scripts/checks/output_capture.py <hookecho binary> <empty folder> 30
```

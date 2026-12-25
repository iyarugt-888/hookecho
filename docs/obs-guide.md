# Using HookEcho with OBS

HookEcho can give OBS (or a second screen) a clean picture of one radar pane — no buttons,
panels or cursor — with the broadcast dressing: clock, source caption, warning crawl, colour
scale, your logo and a title strap. This guide sets that up on desktop. It describes the app's
behaviour as built; it was not walked through with OBS itself when it was written (2026-10-09).

## 1. Dress the picture

In the preferences panel's **Map** page:

- **Streaming overlay** — choose the clock, source caption, warning crawl and colour scale, a
  logo (a PNG path), and the safe margin that keeps them in from the edge (5 % is the broadcast
  convention).
- **Scenes** — set the map the way you want a shot to look and save it as a scene. Scenes hold
  the view, the layers and the dressing. **Alt+1** … **Alt+9** switch to the first nine; or cue
  a scene in preview and press **Take** to put it on. A scene saved at an archive time goes on
  once its scan has loaded; until then the output keeps the scene it has, whole, and the list says
  what it is waiting for. If the scan cannot be loaded the scene is not taken. A scene whose GIS
  layers are gone or unreadable is refused until you press **Take without them**.

## 2. Open the output window

In **Output window** on the same page:

1. Tick **Open the output window**. A window titled **HookEcho Output** opens.
2. **Program shows** — pin it to one pane, so working in the other panes never changes what is on
   air, or choose **Follow the active pane**.
3. **Hold the program view** — the output keeps its own camera: panning or zooming that pane
   in the operator window no longer moves the output, and Take sets it.
4. **Size** — 1920 × 1080, 2560 × 1440 or 3840 × 2160 in *physical* pixels whatever the
   display scaling, or Free size to drag it yourself. If the monitor or window manager gives the
   window another size, that is said beside the setting: OBS would be scaling the picture.
5. **Fullscreen** — fills the monitor the window is on. To put it on another monitor, drag the
   window there first, then tick Fullscreen. **Esc** in the output leaves fullscreen. The window
   reopens where it was left, so a fullscreen output comes back on the same monitor.
6. **Bring the output here** — moves the window, out of fullscreen, to where the operator window
   is, for one left on a monitor that is no longer connected.
7. **Title strap** — a lower-third caption at the bottom left, above the warning crawl. Town names and
   other map labels keep out from under the strap, the clock, the caption and the crawl.

## 3. Capture it in OBS

Add a **Window Capture** source (on macOS, **macOS Screen Capture** with the window method) and
choose **[hookecho.exe]: HookEcho Output** (the process name differs by platform). Set
**Window Match Priority** to *Match title, otherwise find window of same type*: the title is
always "HookEcho Output", and HookEcho reopens the output window at launch where it was, with
the size, fullscreen setting and strap it was left with, so OBS finds it again after a restart. On Windows, the
*Windows 10 (1903 and up)* capture method is the one that captures GPU-drawn windows reliably.

Because the output is sized in physical pixels, a 1920 × 1080 output fills a 1920 × 1080 OBS
canvas without scaling. If it does not line up, right-click the source → **Transform → Fit to
screen**.

## 4. During coverage

- Switch scenes with **Alt+1 … Alt+9** in the operator window; the output follows. The digits without
  Alt still choose products.
- **Streaming mode** (F8) dresses the operator window itself instead, for a single-screen setup;
  **F9** tours the active warnings every 12 seconds.
- A loop for the web: **Export loop (GIF/MP4)**, with MP4 at 30 or 60 fps. In streaming mode
  on a touch screen, the control strip (tap the view) has **Save loop (GIF)**, which captures
  the loop dressed as it is on screen. If a scan does not load
  within 30 seconds, the export pauses and asks what to do rather than recording the wrong scan.
  It stays on the pane it was started in. Changing that pane's radar, product or tilt, closing it,
  or resizing the window ends the loop with the frames it has, and says so.

## What is not supported yet

- Storm cells on an output pinned to an archived pane at another time than the one the operator is
  working in: they are tracked for the operator's pane only, so the output shows none. Warnings,
  discussions and storm reports are fetched for the output's own time, and are missing, never another
  time's, until they arrive.
- Choosing the monitor from a list: drag the output window to the monitor instead. It reopens
  where it was left (since 2026-10-12), so it stays on that monitor; if that monitor is gone, the
  operating system decides where it appears.
- Which pane program shows and a held view are not remembered across restarts either.
- A separate output window on Android or in a browser; there, streaming mode dresses the main view.

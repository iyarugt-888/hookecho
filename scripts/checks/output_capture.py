#!/usr/bin/env python3
"""Run the desktop app on a virtual display and record its output window while an operator works.

    pip install python-xlib; apt install xvfb openbox libxkbcommon-x11-0 ffmpeg tesseract-ocr
    python3 scripts/checks/output_capture.py BINARY OUTDIR [MINUTES]
    python3 scripts/checks/output_capture.py --read OUTDIR        # read a recording again

The operator pans, zooms and switches between a live scene and two archived ones (Alt+1..3, sent
as key presses). ffmpeg records the output window's part of the screen. Afterwards every fifth
second of the recording is read back with OCR: the title strap, clock and caption in one picture
have to belong to the same scene. This is one X display with a software renderer: it says nothing
about OBS, a compositor, a graphics card or a second monitor.
"""
import json
import os
import random
import re
import subprocess
import sys
import time
import urllib.request

W, H, FPS = 1920, 1080, 10
LEFT, DISPLAY, PORT = 1400, ":77", 50077
SCENES = [
    # name, radar, lon, lat, zoom, archive time, the day its clock must show
    ("Live scene", "KTLX", -97.28, 35.33, 7.5, None, None),
    ("Moore scene", "KTLX", -97.55, 35.30, 9.0, "2013-05-20T20:03:56Z", "2013-05-20"),
    ("Tulsa scene", "KINX", -95.70, 36.10, 8.0, "2013-05-20T20:08:00Z", "2013-05-20"),
]


def settings():
    scenes = []
    for name, site, lon, lat, zoom, utc, _ in SCENES:
        when = {"policy": "fixed", "utc": utc} if utc else {"policy": "live"}
        scenes.append({"version": 2, "name": name, "site": site, "lon": lon, "lat": lat, "zoom": zoom,
                       "legend": True, "strap": name, "overlays_on": ["Alerts"], "size": "1920 \u00d7 1080", "time": when,
                       "style": {"clock": True, "caption": True, "crawl": True, "legend": True}})
    # No map behind the picture: its labels are what OCR would read instead.
    return {"default_site": "KTLX", "setup_done": True, "basemap": "none", "overlays_on": ["Alerts"], "scenes": scenes, "local_api": True, "local_api_port": PORT, "mute_alerts": True,
            "output_window": {"open": True, "size": "1080", "fullscreen": False, "strap": "Live scene",
                              "position": [LEFT, 0]}}


def api(path):
    with urllib.request.urlopen(f"http://127.0.0.1:{PORT}/api/v1/{path}", timeout=5) as r:
        return json.load(r)


MONTHS = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()


def ocr(picture, x, y, w, h):
    """The text in part of a picture (PPM bytes), enlarged, light on dark turned round."""
    part = subprocess.run(["ffmpeg", "-v", "error", "-f", "image2pipe", "-c:v", "ppm", "-i", "-", "-vf",
                           f"crop={w}:{h}:{x}:{y},scale=iw*2:-1,format=gray,negate", "-f", "image2pipe", "-c:v",
                           "pgm", "-"], input=picture, capture_output=True, check=True).stdout
    text = subprocess.run(["tesseract", "-", "-", "--psm", "11"], input=part, capture_output=True, check=True,
                          env={**os.environ, "OMP_THREAD_LIMIT": "1"}).stdout
    return text.decode("utf-8", "replace")


def judge(top, bottom, today):
    """What one picture says of itself: (scene, problems). Unreadable parts are named, not guessed."""
    words = " ".join(bottom.split())
    names = [s for s in SCENES if re.search(s[0].replace(" ", r"\s*"), words, re.I)]
    caption = re.search(r"(K[A-Z]{3}).{1,40}?(" + "|".join(MONTHS) + r")\w*\s*(\d+).{1,4}?(\d+[:.]\d\d\s*[AP]M)", words)
    clock = " ".join(top.split())
    corner = re.search(r"(K[A-Z]{3}).{1,6}?(" + "|".join(MONTHS) + r")\w*\s*(\d+).{1,3}?(\d{4})", clock)
    hour = re.search(r"\d+[:.]\d\d\s*[AP]M", clock)
    unread = [n for n, v in (("strap", len(names) == 1), ("caption", caption), ("clock", corner and hour)) if not v]
    if unread:
        return (names[0][0] if len(names) == 1 else None), None, unread
    name, site, *_, day = names[0]
    problems = []
    if caption[1] != site or corner[1] != site:
        problems.append(f"{name}: caption {caption[1]}, clock {corner[1]}, not {site}")
    said = (int(corner[4]), MONTHS.index(corner[2]) + 1, int(corner[3]))
    if day and said != tuple(map(int, day.split("-"))) or not day and said not in today:
        problems.append(f"{name}: the clock says {said}")
    if (caption[2], caption[3]) != (corner[2], corner[3]):
        problems.append(f"{name}: caption {caption[2]} {caption[3]}, clock {corner[2]} {corner[3]}")
    if re.sub(r"\W", "", caption[4]) != re.sub(r"\W", "", hour[0]):
        problems.append(f"{name}: caption {caption[4]}, clock {hour[0]}")
    return name, problems, []


def longest_empty(states):
    """The longest the operator's pane, which the output shows, went without a scan. Seconds."""
    longest, since = 0.0, None
    for now, _, state in states:
        if isinstance(state, dict) and state["panes"][0].get("volume_time_utc"):
            longest, since = max(longest, now - since if since is not None else 0.0), None
        elif since is None:
            since = now
    return round(max(longest, states[-1][0] - since if since is not None else 0.0), 1)


def read_back(out):
    """Read every fifth second of the recording. Writes read.json; true when nothing is mixed."""
    video = os.path.join(out, "output.mkv")
    probe = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v", "-count_packets", "-show_entries",
                            "stream=width,height,nb_read_packets:format=duration", "-of", "json", video],
                           capture_output=True, check=True)
    probe = json.loads(probe.stdout)
    w, h = probe["streams"][0]["width"], probe["streams"][0]["height"]
    # The clock is the radar's own zone, which for a live scene is today or yesterday in UTC.
    made = os.path.getmtime(video)
    today = [tuple(time.gmtime(made - 86400 * d)[:3]) for d in (0, 1)]
    rows = []
    for at in range(2, int(float(probe["format"]["duration"])), 5):
        ppm = subprocess.run(["ffmpeg", "-v", "error", "-ss", str(at), "-i", video, "-frames:v", "1", "-f",
                              "image2pipe", "-c:v", "ppm", "-"], capture_output=True, check=True).stdout
        top, bottom = ocr(ppm, w - 620, 0, 620, 160), ocr(ppm, 0, h - 300, 1100, 300)
        scene, problems, unread = judge(top, bottom, today)
        rows.append({"at": at, "scene": scene, "problems": problems, "unread": unread,
                     **({"text": [top, bottom]} if problems or unread else {})})
    mixed = [r for r in rows if r["problems"]]
    with open(os.path.join(out, "run.json")) as f:
        run = json.load(f)
    summary = {
        "size": [w, h], "frames": int(probe["streams"][0]["nb_read_packets"]),
        "seconds": float(probe["format"]["duration"]), "pictures_read": len(rows),
        "consistent": sum(r["problems"] == [] for r in rows), "mixed": len(mixed),
        "not_fully_readable": sum(bool(r["unread"]) for r in rows),
        "scene_changes": sum(s[1] == "take" for s in run["steps"]), "app_exit": run["app_exit"],
        "longest_without_a_scan_s": longest_empty(run["states"]),
        "memory_mib": [m for m in (x[1] for x in run["states"]) if m][:: max(1, len(run["states"]) // 10)],
        "scenes": {s[0]: sum(r["scene"] == s[0] for r in rows) for s in SCENES},
    }
    with open(os.path.join(out, "read.json"), "w") as f:
        json.dump({"summary": summary, "pictures": rows}, f, indent=1)
    print(json.dumps(summary, indent=1))
    for r in mixed:
        print(r["at"], r["problems"])
        subprocess.run(["ffmpeg", "-y", "-v", "error", "-ss", str(r["at"]), "-i", video, "-frames:v", "1",
                        os.path.join(out, f"look-{r['at']}.png")], check=True)
    # OCR takes one digit for another now and then: a flagged picture is one to look at.
    return not mixed and bool(summary["consistent"])


def main():
    if sys.argv[1] == "--read":
        sys.exit(0 if read_back(os.path.abspath(sys.argv[2])) else 1)
    record()
    sys.exit(0 if read_back(os.path.abspath(sys.argv[2])) else 1)


def record():
    from Xlib import X, XK, display
    from Xlib.ext import xtest
    binary, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    minutes = float(sys.argv[3]) if len(sys.argv) > 3 else 30
    config = os.path.join(out, "home", "config", "hookecho")
    os.makedirs(config, exist_ok=True)
    with open(os.path.join(config, "settings.json"), "w") as f:
        json.dump(settings(), f)
    env = {**os.environ, "DISPLAY": DISPLAY, "XDG_CONFIG_HOME": os.path.join(out, "home", "config"),
           "XDG_DATA_HOME": os.path.join(out, "home", "data"), "XDG_CACHE_HOME": os.path.join(out, "home", "cache")}
    env.pop("WAYLAND_DISPLAY", None)
    log = open(os.path.join(out, "app.log"), "w")
    started = []

    def start(*args, **kw):
        started.append(subprocess.Popen(args, env=env, **kw))
        return started[-1]

    try:
        start("Xvfb", DISPLAY, "-screen", "0", f"{LEFT + W + 40}x{H + 60}x24",  # room for the window frame
              stderr=subprocess.DEVNULL)
        time.sleep(2)
        start("openbox", stderr=subprocess.DEVNULL)
        time.sleep(1)
        app = start(binary, stdout=log, stderr=log)
        d = display.Display(DISPLAY)

        def find(node, title):
            for w in node.query_tree().children:
                if (w.get_wm_name() or "") == title:
                    return w
                hit = find(w, title)
                if hit:
                    return hit
            return None

        root, output = d.screen().root, None
        for _ in range(120):
            time.sleep(1)
            output = find(root, "HookEcho Output")
            if output and find(root, "HookEcho"):
                break
        operator = find(root, "HookEcho")
        if not (output and operator):
            raise SystemExit("the app's two windows never opened: see app.log")
        frame = output
        while frame.query_tree().parent != root:
            frame = frame.query_tree().parent
        outer = operator
        while outer.query_tree().parent != root:
            outer = outer.query_tree().parent
        outer.configure(x=0, y=0, width=LEFT, height=1040)
        time.sleep(15)
        g = output.get_geometry()
        at = output.translate_coords(root, 0, 0)
        place = {"width": g.width, "height": g.height, "x": -at.x, "y": -at.y}
        print("output window", place, flush=True)

        def key(*names):
            codes = [d.keysym_to_keycode(XK.string_to_keysym(n)) for n in names]
            events = [(X.KeyPress, c) for c in codes] + [(X.KeyRelease, c) for c in reversed(codes)]
            for kind, code in events:  # as slowly as a hand does it
                xtest.fake_input(d, kind, code)
                d.sync()
                time.sleep(0.15)

        def pointer(x, y):
            xtest.fake_input(d, X.MotionNotify, x=x, y=y)
            d.sync()

        def drag(dx, dy):
            pointer(700, 500)
            xtest.fake_input(d, X.ButtonPress, 1)
            for i in range(1, 6):
                pointer(700 + dx * i // 5, 500 + dy * i // 5)
                time.sleep(0.05)
            xtest.fake_input(d, X.ButtonRelease, 1)
            d.sync()
        video = os.path.join(out, "output.mkv")
        rec = start("ffmpeg", "-y", "-v", "error", "-f", "x11grab", "-framerate", str(FPS), "-video_size",
                    f"{place['width']}x{place['height']}", "-i", f"{DISPLAY}+{place['x']},{place['y']}", "-t",
                    str(int(minutes * 60)), "-c:v", "libx264", "-preset", "ultrafast", "-crf", "20", "-pix_fmt",
                    "yuv420p", video, stdin=subprocess.DEVNULL)
        began, rng, steps, states = time.time(), random.Random(11), [], []
        next_scene, shot = began + 45, 10
        which = 0
        while rec.poll() is None:
            now = time.time() - began
            if time.time() >= next_scene and now < minutes * 60 - 60:
                which = (which + 1 + rng.randrange(len(SCENES) - 1)) % len(SCENES)
                # Now and then a second Take right behind the first.
                if rng.random() < 0.25:
                    key("Alt_L", str((which + 1) % len(SCENES) + 1))
                    time.sleep(0.3)
                key("Alt_L", str(which + 1))
                steps.append([round(now, 1), "take", SCENES[which][0]])
                next_scene = time.time() + 45
            elif rng.random() < 0.5:
                drag(rng.randrange(-120, 120), rng.randrange(-80, 80))
                steps.append([round(now, 1), "pan"])
            try:
                with open(f"/proc/{app.pid}/status") as f:
                    rss = int(re.search(r"VmRSS:\s+(\d+)", f.read()).group(1)) // 1024
                pane = api("state")
                states.append([round(now, 1), rss, pane])
            except (OSError, AttributeError) as e:
                states.append([round(now, 1), None, str(e)])
            if now > shot:  # the operator's side, now and then
                shot = now + 60
                subprocess.run(["ffmpeg", "-y", "-v", "error", "-f", "x11grab", "-video_size", f"{LEFT}x{H}", "-i",
                                f"{DISPLAY}+0,0", "-frames:v", "1", os.path.join(out, f"operator-{int(now)}.png")])
            time.sleep(4)
        with open(os.path.join(out, "run.json"), "w") as f:
            json.dump({"place": place, "app_exit": app.poll(), "steps": steps, "states": states}, f)
    finally:
        for p in reversed(started):
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(20)
                except subprocess.TimeoutExpired:
                    p.kill()


if __name__ == "__main__":
    main()

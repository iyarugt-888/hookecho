#!/usr/bin/env python3
"""An adb with a pretend watch behind it, for energy.py's selftest and tests.

What it prints is written by hand in the layout Android's own source prints. It was not recorded
from a watch, and its numbers are invented. The file named by FAKE_ADB holds the seconds gone by
("t"), the arm, and what is to go wrong: "powered_at", "skip" (refreshes that do not come),
"offline" (a span with no answer), "saver_at" (a setting that changes on the way).
"""
import json
import os
import sys

EPOCH = 1798300800
APP = "io.hookecho.HookEcho"


def main(argv):
    with open(os.environ["FAKE_ADB"]) as f:
        s = json.load(f)
    t, on = s["t"], s.get("arm") == "enabled"
    if argv[:1] == ["-s"]:
        argv = argv[2:]
    cmd = argv[1]
    a, b = s.get("offline", (0, 0))
    if a <= t < b:
        sys.exit("adb: device offline")
    if cmd.startswith("date"):
        return EPOCH + t
    if cmd.startswith("getprop"):
        return {"ro.product.model": "Fake Watch", "ro.build.fingerprint": "fake/watch:14/F/1:user/release-keys",
                "ro.build.version.sdk": "34"}[cmd.split()[1]]
    if cmd.startswith("settings get"):
        return {"low_power": "1" if t >= s.get("saver_at", 1e12) else "0"}.get(cmd.split()[-1], "1")
    if cmd == "wm density":
        return "Physical density: 320"
    if cmd.startswith("dumpsys package"):
        return f"""Packages:
  Package [{APP}] (1a2b3c):
    userId=10123
    versionCode=61 minSdk=30 targetSdk=34
    versionName=0.9.0
    lastUpdateTime=2026-12-29 10:00:00"""
    if cmd == "dumpsys battery":
        used = t * (9 if on else 7) / 3600
        return f"""Current Battery Service state:
  AC powered: false
  USB powered: {str(t >= s.get("powered_at", 1e12)).lower()}
  Wireless powered: false
  Dock powered: false
  Max charging current: 0
  Charge counter: {round((400 - used) * 1000)}
  status: 3
  health: 2
  present: true
  level: {round(96 - used / 4.5)}
  scale: 100
  voltage: 3987
  temperature: {290 + (12 if on and t > 1800 else 0)}
  technology: Li-ion"""
    if cmd == "dumpsys thermalservice":
        return f"IsStatusOverride: false\nThermalEventListeners:\n\tcallbacks: 2\nThermal Status: {1 if on and 1800 < t < 5400 else 0}\nCached temperatures:"
    if cmd == "dumpsys batterystats --checkin":
        n = t // 900
        mine = [
            f"9,10123,l,nt,0,0,{n * 61000},{n * 4100},0,0,{n * 60},{n * 40},0,0,{n * 900},{n * 200},0,3,0,0",
            f"9,10123,l,wua,*walarm*:{APP}/androidx.work.impl.background.systemalarm.ConstraintProxy,2",
            f"9,10123,l,jb,{APP}/androidx.work.impl.background.systemjob.SystemJobService,{n * 4000},{n},{n * 4000},{n}",
            f"9,10123,l,wl,*job*/{APP}/androidx.work,0,f,0,0,0,0,{n * 4000},p,{n},0,1200,{n * 4000},0,bp,0,0,0,0,0,w,0,0,0,0",
        ] if on else []
        return "\n".join([
            "9,0,i,vers,36,216,F,F", f"9,0,i,uid,10123,{APP}", "9,0,i,uid,10055,com.example.other",
            f"9,0,l,bt,0,{t * 1000},{t * 100},{t * 1000},{t * 100},0,0,0,455000,400000,410000,{t * 900}",
            f"9,0,l,m,{t * 20},0,0,0,0,0,0,0,0,0,0,0", f'9,0,l,wr,"119 rtc",{n * 100},{n * (2 if on else 1)}',
            "9,10055,l,nt,0,0,99999999,99999999,0,0,0,0,0,0,0,0,0,0,0,0", *mine])
    if cmd.startswith("logcat -d"):
        line = "  {}.512  1500  1533 I WM-WorkerWrapper: Worker result {} for Work [ id=3f2a-{}, tags={{ {}, x }} ]"
        ends = [line.format(EPOCH + 900 * i + 30, "SUCCESS", 1, f"{APP}.wear.RefreshWorker")
                for i in range(t // 900 + 1) if on and i not in s.get("skip", []) and 900 * i + 30 <= t]
        return "--------- beginning of main\n" + "\n".join(ends)
    if cmd == "dumpsys location":
        return f"  Historical Aggregate Location Provider Data:\n    10123/{APP}: min/max interval = 0s/0s, total/active/foreground duration = +20s/+12s500ms/+20s, locations = 3" if on else ""
    # Settings and key presses: done.
    return ""


print(main(sys.argv[1:]))

#!/usr/bin/env python3
"""Measure what HookEcho does on a watch: charge, heat, bytes, wakeups and missed updates.

    energy.py selftest                                  no watch needed: a fake adb, no numbers kept
    energy.py scenarios                                 what each run does and what its baseline is
    energy.py run --scenario idle --arm baseline --minutes 1440 --out runs/a1.json
    energy.py run --scenario idle --arm enabled  --minutes 1440 --out runs/b1.json
    energy.py compare runs/*.json                       the difference, with its spread; no verdict

Standard library only. It reads with adb and writes one JSON file a run, holding only this app's
numbers and the watch's model and build: no serial number, network name, place or other app. Raw
dumps are not kept. `run` resets the watch's battery statistics, so use a watch meant for testing.
"""
import argparse
import csv
import json
import os
import re
import shlex
import statistics
import subprocess
import sys
import tempfile
import time

APP = "io.hookecho.HookEcho"
MAP = f"{APP}/.wear.MapActivity"
SCHEMA = 1
WORKERS = ("RefreshWorker", "PinWorker", "UpdateWorker")

# start: what the script does to begin. The person sets the rest up as told; it is asked, not assumed.
SCENARIOS = {
    "idle": dict(start="input keyevent KEYCODE_SLEEP",
                 baseline="A watch face with no HookEcho slot or tile; HookEcho installed and never opened since the last boot.",
                 enabled="The same face and brightness, HookEcho opened once, refresh at the --period, no slots or tiles."),
    "face": dict(start="input keyevent KEYCODE_SLEEP",
                 baseline="The face without HookEcho slots; everything else as in the enabled run.",
                 enabled="The same face with its HookEcho slots filled and the radar tile added."),
    "loop": dict(start=f"am start -n {MAP} --es screen radar",
                 baseline="The map open with the loop paused, screen kept on by the same setting in both runs.",
                 enabled="The same view with the loop playing."),
    "offscreen": dict(start=f"am start -n {MAP} --es screen radar; sleep 60; input keyevent KEYCODE_HOME",
                      baseline="The earlier build used the same way (compare with --allow-build-change).",
                      enabled="The map left open behind the face. Nothing but the scheduled refresh should run."),
    "pins": dict(start=f"am start -n {MAP} --es screen dashboard",
                 baseline="The dashboard with no pins.",
                 enabled="The same dashboard with the same two model pins each time."),
    "location": dict(start="input keyevent KEYCODE_SLEEP",
                     baseline="Location set by hand in HookEcho.",
                     enabled="Location Automatic, the same walk on the same route."),
    "radio": dict(start="input keyevent KEYCODE_SLEEP",
                  baseline="The phone in reach all the time.",
                  enabled="The phone out of reach and back on a written schedule, the same in every run."),
}
# What has to be the same in two runs for their difference to mean anything.
MATCH = ("model", "fingerprint", "sdk", "density", "font_scale", "brightness", "auto_brightness", "always_on", "saver", "app_build")


class Trouble(Exception):
    """The run cannot count, in words."""


# ---- reading what Android prints ----

def battery(text):
    """`dumpsys battery`: percent, µAh left when the gauge gives it, °C, and whether it is on power."""
    def field(name):
        m = re.search(rf"^\s*{re.escape(name)}:\s*(\S+)", text, re.M | re.I)
        return m and m.group(1)
    level = field("level")
    if level is None:
        raise Trouble("dumpsys battery gave no level")
    scale = int(field("scale") or 100)
    counter = int(field("charge counter") or 0)
    heat = field("temperature")
    powered = any(m.group(1) == "true" for m in re.finditer(r"^\s*\w[\w ]* powered:\s*(\w+)", text, re.M))
    return dict(percent=100 * int(level) / scale, uah=counter if counter > 0 else None,
                celsius=int(heat) / 10 if heat else None, powered=powered or field("status") in ("2", "5"))


def thermal(text):
    """`dumpsys thermalservice`: 0 none to 6 shutdown, or None where the watch does not say."""
    m = re.search(r"Thermal Status:\s*(\d+)", text)
    return int(m.group(1)) if m else None


def package(text):
    """`dumpsys package APP`: uid and which build is installed."""
    uid = re.search(r"\b(?:userId|appId)=(\d+)", text)
    if not uid:
        raise Trouble(f"{APP} is not installed on this watch")
    code = re.search(r"versionCode=(\d+)", text)
    name = re.search(r"versionName=(\S+)", text)
    stamp = re.search(r"lastUpdateTime=(.+)", text)
    return int(uid.group(1)), " · ".join(m.group(1).strip() if m else "?" for m in (name, code, stamp))


def checkin(text, uid):
    """`dumpsys batterystats --checkin` since the reset: this app's rows, and the watch's own totals."""
    # A wakeup reason is quoted and can hold commas.
    rows = [r for r in csv.reader(l for l in text.splitlines() if l.startswith("9,")) if len(r) > 3]
    mine = [r for r in rows if r[1] == str(uid) and r[2] == "l"]
    whole = [r for r in rows if r[1] == "0" and r[2] == "l"]
    if not any(r[3] == "bt" for r in whole):
        raise Trouble("batterystats gave no totals; its checkin format is not the one this script reads")

    def ints(row, *at):
        return [int(row[4 + i]) if len(row) > 4 + i and row[4 + i].lstrip("-").isdigit() else 0 for i in at]

    def total(kind, *at):
        return sum(sum(ints(r, *at)) for r in mine if r[3] == kind)

    def named(kind, at):
        out = {}
        for r in mine:
            if r[3] == kind and len(r) > 4 + at:
                name = r[4].replace(APP, "app")
                out[name] = out.get(name, 0) + ints(r, at)[0]
        return out

    misc = next((r for r in whole if r[3] == "m"), None)
    reasons = [r for r in whole if r[3] == "wr"]
    return dict(
        # Mobile, Wi-Fi and Bluetooth. What the phone carries for the watch may be counted elsewhere.
        rx_bytes=total("nt", 0, 2, 10), tx_bytes=total("nt", 1, 3, 11),
        wakeup_alarms=named("wua", 1), jobs=named("jb", 2),
        # name, full ms, f, count, …, partial ms, p, count: the partial ones keep the processor up.
        wakelock_ms=sum(int(r[i - 1]) for r in mine if r[3] == "wl" for i in range(5, len(r)) if r[i] == "p" and r[i - 1].isdigit()),
        device_wakeups=sum(ints(r, 2)[0] for r in reasons) if reasons else None,
        screen_on_ms=ints(misc, 0)[0] if misc else None,
    )


def location(text):
    """`dumpsys location`: how often and how long this app asked, or None where it is not listed so."""
    fixes = seconds = 0
    seen = False
    for line in text.splitlines():
        if APP not in line or "total/active/foreground duration" not in line:
            continue
        seen = True
        m = re.search(r"locations = (\d+)", line)
        fixes += int(m.group(1)) if m else 0
        m = re.search(r"foreground duration = [^/]*/\+?([^/]*)/", line)
        for n, unit in re.findall(r"(\d+)(ms|[dhms])", m.group(1) if m else ""):
            seconds += int(n) * dict(d=86400, h=3600, m=60, s=1, ms=.001)[unit]
    return dict(fixes=fixes, active_s=round(seconds)) if seen else None


WORK = re.compile(r"^\s*(\d+\.\d+)\s.*Worker result (\w+) for Work \[ id=([0-9a-f-]+), tags=\{(.*?)\}")


def work(text):
    """What WorkManager itself logged of each worker's end: (epoch s, id, worker, result)."""
    out = set()
    for line in text.splitlines():
        m = WORK.match(line)
        name = m and next((w for w in WORKERS if w in m.group(4)), None)
        if name:
            out.add((float(m.group(1)), m.group(3), name, m.group(2)))
    return out


def updates(ends, period_s, start, end):
    """
    The schedule against what came. A window of one period in which no refresh ended well is a
    missed update. A SUCCESS after two RETRYs may be the worker giving up, so it is not counted as
    an update either; those are given by themselves.
    """
    mine = sorted(e for e in ends if e[2] == "RefreshWorker" and start <= e[0] <= end)
    good, doubtful, tries = [], 0, {}
    for at, ident, _, result in mine:
        if result == "RETRY":
            tries[ident] = tries.get(ident, 0) + 1
            continue
        if result == "SUCCESS" and tries.pop(ident, 0) < 2:
            good.append(at)
        else:
            doubtful += 1
    windows = int((end - start) // period_s)
    missed = sum(not any(start + i * period_s <= t < start + (i + 1) * period_s for t in good) for i in range(windows))
    edges = [start, *good, end]
    return dict(expected=windows, missed=missed, updates=len(good), uncertain=doubtful,
                retries=sum(e[3] == "RETRY" for e in mine), longest_gap_s=round(max(b - a for a, b in zip(edges, edges[1:]))))


# ---- a run ----

class Watch:
    def __init__(self, adb, serial):
        self.base = [*shlex.split(adb), *(["-s", serial] if serial else [])]

    def sh(self, command, need=True):
        try:
            p = subprocess.run([*self.base, "shell", command], capture_output=True, text=True, errors="replace", timeout=180)
        except (OSError, subprocess.TimeoutExpired) as e:
            raise Trouble(f"adb: {e}") from e
        if p.returncode and need:
            raise Trouble(f"adb shell {command.split()[0]}: {(p.stderr or p.stdout).strip()[:200]}")
        return p.stdout

    def clock(self):
        return int(self.sh("date +%s").strip())


def setup(watch):
    def prop(name): return watch.sh(f"getprop {name}").strip()
    def setting(space, name): return watch.sh(f"settings get {space} {name}").strip()
    uid, build = package(watch.sh(f"dumpsys package {APP}"))
    return uid, dict(
        model=prop("ro.product.model"), fingerprint=prop("ro.build.fingerprint"), sdk=prop("ro.build.version.sdk"),
        density=watch.sh("wm density").strip().split()[-1:], font_scale=setting("system", "font_scale"),
        brightness=setting("system", "screen_brightness"), auto_brightness=setting("system", "screen_brightness_mode"),
        always_on=setting("secure", "doze_always_on"), saver=setting("global", "low_power"), app_build=build,
    )


def run(watch, args, sleep=time.sleep):
    uid, meta = setup(watch)
    first = battery(watch.sh("dumpsys battery"))
    if first["powered"]:
        raise Trouble("The watch is on power. Take it off and use adb over Wi-Fi")
    watch.sh("logcat -G 4M", need=False)
    watch.sh("dumpsys batterystats --reset")
    start = watch.clock()
    watch.sh(SCENARIOS[args.scenario]["start"])
    end = start + args.minutes * 60
    ends, problems = set(), []
    heat = [dict(t=0, celsius=first["celsius"], status=thermal(watch.sh("dumpsys thermalservice", need=False)))]
    now = start
    while now < end:
        # Each look wakes the watch, the same number of times in both arms.
        sleep(min(args.sample * 60 if args.sample else end - now, end - now))
        try:
            now = watch.clock()
            b = battery(watch.sh("dumpsys battery"))
            heat.append(dict(t=now - start, celsius=b["celsius"], status=thermal(watch.sh("dumpsys thermalservice", need=False))))
            ends |= work(watch.sh("logcat -d -v epoch -s WM-WorkerWrapper"))
            if b["powered"]:
                raise Trouble("The watch was put on power during the run")
        except Trouble as e:
            if "on power" in str(e):
                raise
            # Out of reach is part of some runs. It is written down, and the end is still needed.
            problems.append(dict(t=now - start, problem=str(e)))
            now = min(end, now + max(60, args.sample * 60)) if now < end else now
            if len(problems) > 50:
                raise
    # A day's run is not thrown away because the watch is out of reach at its end.
    for left in reversed(range(30)):
        try:
            watch.clock()
            break
        except Trouble:
            if not left:
                raise
            sleep(60)
    last = battery(watch.sh("dumpsys battery"))
    end = watch.clock()
    after = setup(watch)[1]
    if after != meta:
        raise Trouble("The watch's settings or build changed during the run: " + ", ".join(k for k in meta if meta[k] != after[k]))
    stats = checkin(watch.sh("dumpsys batterystats --checkin"), uid)
    status = [h["status"] for h in heat if h["status"] is not None]
    return dict(
        schema=SCHEMA, kind="run", scenario=args.scenario, arm=args.arm, minutes=args.minutes, sample=args.sample,
        period=args.period, start=start, seconds=end - start, device=meta, note=args.note,
        charge=dict(percent=round(first["percent"] - last["percent"], 2),
                    mah=round((first["uah"] - last["uah"]) / 1000, 2) if first["uah"] and last["uah"] else None),
        thermal=dict(samples=heat, max_celsius=max((h["celsius"] for h in heat if h["celsius"] is not None), default=None),
                     # A change to a higher status, not every sample that was warm.
                     events=sum(b > max(a, 0) for a, b in zip(status, status[1:])) if status else None),
        app=stats, location=location(watch.sh("dumpsys location", need=False)),
        updates=updates(ends, args.period * 60, start, end), problems=problems,
    )


# ---- two arms ----

METRICS = (
    ("charge used, mAh", lambda r: r["charge"]["mah"]),
    ("charge used, %", lambda r: r["charge"]["percent"]),
    ("highest battery, °C", lambda r: r["thermal"]["max_celsius"]),
    ("thermal events", lambda r: r["thermal"]["events"]),
    ("bytes received", lambda r: r["app"]["rx_bytes"]),
    ("bytes sent", lambda r: r["app"]["tx_bytes"]),
    ("app wakeup alarms", lambda r: sum(r["app"]["wakeup_alarms"].values())),
    ("app jobs", lambda r: sum(r["app"]["jobs"].values())),
    ("app wakelock, s", lambda r: r["app"]["wakelock_ms"] / 1000),
    ("watch wakeups, all", lambda r: r["app"]["device_wakeups"]),
    ("screen on, min", lambda r: None if r["app"]["screen_on_ms"] is None else r["app"]["screen_on_ms"] / 60000),
    ("updates missed", lambda r: r["updates"]["missed"]),
    ("longest gap, min", lambda r: r["updates"]["longest_gap_s"] / 60),
)


def compare(runs, build_change=False):
    """The table's rows, and what limits them. Raises when the runs are not two arms of one thing."""
    arms = {a: [r for r in runs if r["arm"] == a] for a in ("baseline", "enabled")}
    if not all(arms.values()):
        raise Trouble("Both a baseline and an enabled run are needed")
    one = runs[0]
    for r in runs:
        for key in ("schema", "scenario", "minutes", "sample", "period"):
            if r[key] != one[key]:
                raise Trouble(f"Not matched: {key} is {r[key]} and {one[key]}")
        for key in MATCH:
            if r["device"][key] != one["device"][key] and not (build_change and key == "app_build"):
                raise Trouble(f"Not matched: {key} is {r['device'][key]} and {one['device'][key]}")
        if abs(r["seconds"] - r["minutes"] * 60) > r["minutes"] * 3 + 120:
            raise Trouble(f"A run lasted {r['seconds']} s, not {r['minutes'] * 60}")
    if build_change:
        for arm, rs in arms.items():
            if len({r["device"]["app_build"] for r in rs}) > 1:
                raise Trouble(f"The {arm} runs are of different builds")
    rows = []
    for name, get in METRICS:
        a, b = ([get(r) for r in arms[k]] for k in ("baseline", "enabled"))
        known = None not in a + b
        rows.append((name, a, b, statistics.mean(b) - statistics.mean(a) if known else None))
    notes = ["No battery verdict: this is the difference between these runs and nothing more."]
    n = min(map(len, arms.values()))
    if n < 3:
        notes.append(f"{n} run{'s' * (n > 1)} an arm: how much it varies by itself is not known. Repeat each three times or more.")
    if one["minutes"] < 1440:
        notes.append(f"{one['minutes']} minutes. Do not scale it to a day.")
    if any(r["problems"] for r in runs):
        notes.append(f"{sum(len(r['problems']) for r in runs)} looks at the watch failed; see problems in the files.")
    return rows, notes


def table(rows, notes):
    def cell(v):
        if None in v:
            return "not given"
        mid = f"{statistics.mean(v):.10g}" if len(v) == 1 else f"{statistics.mean(v):.4g} ({min(v):.4g} to {max(v):.4g})"
        return mid
    out = [f"{'':22}{'baseline':>26}{'enabled':>26}{'difference':>14}"]
    out += [f"{n:22}{cell(a):>26}{cell(b):>26}{'—' if d is None else format(d, '+.4g'):>14}" for n, a, b, d in rows]
    return "\n".join(out + ["", *notes])


# ---- without a watch ----

def selftest():
    """Both arms from start to finish through the fake adb, as a real one is called."""
    here = os.path.dirname(os.path.abspath(__file__))
    adb = f"{shlex.quote(sys.executable)} {shlex.quote(os.path.join(here, 'fake_adb.py'))}"
    before = os.environ.get("FAKE_ADB")
    with tempfile.TemporaryDirectory() as tmp:
        state = os.path.join(tmp, "state.json")
        os.environ["FAKE_ADB"] = state

        def fake(**has):
            with open(state, "w") as f:
                json.dump(dict(t=0, **has), f)

        def sleep(s):
            with open(state) as f:
                o = json.load(f)
            with open(state, "w") as f:
                json.dump(dict(o, t=o["t"] + s), f)

        def one(arm, **has):
            fake(arm=arm, **has)
            args = argparse.Namespace(scenario="idle", arm=arm, minutes=120, sample=15, period=15, note="fake adb")
            return json.loads(json.dumps(run(Watch(adb, "fake"), args, sleep)))
        try:
            runs = [one("baseline"), one("enabled")]
        finally:
            if before is None:
                del os.environ["FAKE_ADB"]
            else:
                os.environ["FAKE_ADB"] = before
    return runs


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="do", required=True)
    sub.add_parser("selftest")
    sub.add_parser("scenarios")
    r = sub.add_parser("run")
    r.add_argument("--scenario", choices=SCENARIOS, required=True)
    r.add_argument("--arm", choices=("baseline", "enabled"), required=True)
    r.add_argument("--minutes", type=int, required=True)
    r.add_argument("--sample", type=int, default=15, help="minutes between looks at the watch; 0 only at the end")
    r.add_argument("--period", type=int, default=15, help="the refresh interval set in HookEcho, minutes")
    r.add_argument("--out", required=True)
    r.add_argument("--note", default="")
    r.add_argument("--serial")
    r.add_argument("--adb", default="adb")
    r.add_argument("--yes", action="store_true", help="the watch is set up as the scenario says")
    c = sub.add_parser("compare")
    c.add_argument("runs", nargs="+")
    c.add_argument("--allow-build-change", action="store_true", help="the arms are two builds of the app")
    args = p.parse_args(argv)
    try:
        if args.do == "scenarios":
            for name, s in SCENARIOS.items():
                print(f"{name}\n  baseline: {s['baseline']}\n  enabled:  {s['enabled']}\n  begins:   {s['start']}")
        elif args.do == "selftest":
            print(table(*compare(selftest())))
            print("\nFake adb, invented numbers: this shows that the script runs, and nothing about a watch.")
        elif args.do == "compare":
            print(table(*compare([json.load(open(f)) for f in args.runs], args.allow_build_change)))
        else:
            if args.minutes < 1 or args.sample < 0 or args.period < 15:
                raise Trouble("--minutes from 1, --sample from 0, --period from 15")
            if os.path.exists(args.out):
                raise Trouble(f"{args.out} is there already")
            print(f"{args.scenario}, {args.arm}: {SCENARIOS[args.scenario][args.arm]}")
            if not args.yes and input("Set up so, off the charger, statistics may be reset? [y/N] ").strip().lower() != "y":
                raise Trouble("Not started")
            got = run(Watch(args.adb, args.serial), args)
            os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
            with open(args.out, "w") as f:
                json.dump(got, f, indent=1)
            print(f"wrote {args.out}")
    except Trouble as e:
        print(f"energy: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())

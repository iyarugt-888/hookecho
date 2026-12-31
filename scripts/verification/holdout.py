"""An event-disjoint evaluation of the shipped tornado marker: events drawn from a year no rule was
chosen on, with the detector and this protocol frozen before anything was scored.

    python3 scripts/fusion/stormevents.py fetch 2026
    python3 scripts/verification/holdout.py draw            # once: the windows and protocol.json
    python3 scripts/verification/holdout.py run EXPORTS [JOBS]
    python3 scripts/verification/holdout.py retry EXPORTS   # windows a dropped connection lost
    python3 scripts/verification/holdout.py score EXPORTS   # results.json and results.md

Everything is under docs/verification/marker-holdout. `--design DIR` before the verb takes another
set: its settings are DIR/design.json and it is drawn, run and scored in DIR (the next one is
docs/verification/marker-holdout-2027). `draw` and `run` and `score` all read SETTINGS from here; protocol.json records them with a digest of every detector source file, and
`run` and `score` stop when either has changed. Nothing here reads or sets a threshold.

Designs, never pooled, since each has its own base rate:
- severe      radar-days with a severe report, any mode: what an ordinary severe day looks like
- quiet       radar-days with none: every marker is false
- nontornadic radar-days with five or more severe reports and no tornado
- weak        EF0, EF1 and EFU tornadoes within 100 km of their nearest radar
- distant     tornadoes 100-150 km from their nearest radar
- qlcs, supercell  tornadoes whose Storm Events narrative names that storm type

Truth is NOAA Storm Events, one row a tornado: the rows of one tornado's counties are joined. The
backtest's own reports and surveys are used only to say how often they repeat a tornado, and to
keep a marker that lies on one from being called false.
"""

import argparse
import collections
import csv
import datetime as dt
import glob
import gzip
import hashlib
import json
import os
import random
import re
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path[:0] = [HERE, os.path.join(REPO, "scripts", "fusion")]
import stratify  # noqa: E402
from stormevents import epoch_min, ground_km, on_track, utc  # noqa: E402

OUT = os.path.join(REPO, "docs", "verification", "marker-holdout")
CACHE = os.path.join(REPO, "target", "backtest-cache")
MARKER = "tornado_marker"

SETTINGS = {
    "year": 2026,
    "seed": 2026,
    "range_km": 150.0,
    "match_km": 10.0,
    "match_min": 15,
    "weak_max_km": 100.0,
    "distant_min_km": 100.0,
    "nontornadic_min_reports": 5,
    # In the order drawn. The two base-rate designs come first, so that nothing is taken out of
    # their pools but earlier-consulted dates.
    "designs": [
        # design, windows, minutes opened before the event, volumes
        ["severe", 50, 20, 8],
        ["quiet", 40, 0, 8],
        ["nontornadic", 40, 20, 8],
        ["qlcs", 40, 35, 12],
        ["supercell", 40, 35, 12],
        ["distant", 30, 35, 12],
        ["weak", 40, 35, 12],
    ],
    "lead_steps_min": [0, 5, 10, 15, 20, 25],
    "bootstrap_replicates": 1000,
}

QLCS = re.compile(r"\bQLCS\b|quasi-?\s?linear|squall line|\bbow(?:ing)? (?:echo|segment|line)"
                  r"|\bline of (?:strong |severe |thunder)*storms|linear (?:convective|mode|storm)", re.I)
SUPERCELL = re.compile(r"super-?cell", re.I)
SEVERE = {"Tornado", "Hail", "Thunderstorm Wind"}


# --- Storm Events -----------------------------------------------------------------------------------

def storm_type(event, episode):
    """(type, where it is said, the words) from NWS narratives: the event's own when it names one,
    else the episode's, which covers every storm of the day."""
    for source, text in (("event", event), ("episode", episode)):
        hits = [(t, m) for t, m in (("qlcs", QLCS.search(text)), ("supercell", SUPERCELL.search(text))) if m]
        if hits:
            quote = " / ".join(m.group(0) for _, m in hits)
            return ("mixed" if len(hits) == 2 else hits[0][0]), source, " ".join(quote.split())
    return "unlabelled", "", ""


def read_events(year, cache=CACHE):
    """Every severe Storm Events row of `year` as a dict; the newest edition of the file."""
    paths = sorted(glob.glob(os.path.join(cache, "stormevents", f"StormEvents_details-*_d{year}_c*.csv.gz")))
    if not paths:
        sys.exit(f"no Storm Events file for {year}: run scripts/fusion/stormevents.py fetch {year}")
    out, unplaced = [], collections.Counter()
    with gzip.open(paths[-1], "rt", encoding="latin-1") as f:
        for r in csv.DictReader(f):
            if r["EVENT_TYPE"] not in SEVERE:
                continue
            try:
                b = (float(r["BEGIN_LON"]), float(r["BEGIN_LAT"]))
                e = (float(r["END_LON"] or b[0]), float(r["END_LAT"] or b[1]))
                t0 = epoch_min(utc(r["BEGIN_DATE_TIME"], r["CZ_TIMEZONE"]))
                t1 = epoch_min(utc(r["END_DATE_TIME"], r["CZ_TIMEZONE"]))
            except (ValueError, KeyError, IndexError):
                unplaced[r["EVENT_TYPE"]] += 1
                continue
            kind, basis, quote = storm_type(r["EVENT_NARRATIVE"], r["EPISODE_NARRATIVE"])
            out.append({"id": r["EVENT_ID"], "episode": r["EPISODE_ID"], "kind": r["EVENT_TYPE"],
                        "t0": t0, "t1": max(t0, t1), "b": b, "e": e, "ef": r["TOR_F_SCALE"] or "?",
                        "type": kind, "basis": basis, "quote": quote})
    return out, unplaced, os.path.basename(paths[-1])


def join_counties(rows):
    """One record a tornado: a row that begins where and when another of its episode ended is the
    same tornado in the next county."""
    done = []
    for r in sorted((r for r in rows if r["kind"] == "Tornado"), key=lambda r: (r["t0"], r["t1"], r["id"])):
        for t in done:
            if (t["episode"] == r["episode"] and abs(r["t0"] - t["t1"]) <= 2
                    and ground_km(t["e"], r["b"]) <= 2 and r["b"] != t["b"]):
                t["parts"].append(r)
                t["ids"].append(r["id"])
                t["t1"], t["e"] = max(t["t1"], r["t1"]), r["e"]
                t["ef"] = max(t["ef"], r["ef"], key=rating)
                if t["type"] == "unlabelled" or (t["basis"], r["basis"]) == ("episode", "event"):
                    t.update(type=r["type"], basis=r["basis"], quote=r["quote"])
                break
        else:
            done.append({**r, "ids": [r["id"]], "parts": [r]})
    return done


def rating(ef):
    return int(ef[-1]) if ef[-1:].isdigit() else -1


def on_tornado(minute, p, tornado):
    """Whether a marker at `p` verifies on a tornado: 10 km of its path, 15 minutes either side."""
    return any(on_track(minute, p, (t["t0"], t["t1"], t["b"], t["e"])) for t in tornado["parts"])


# --- the draw ---------------------------------------------------------------------------------------

def radars():
    """Every WSR-88D of the contiguous states, from the app's own registry."""
    text = open(os.path.join(REPO, "vendor/nexrad-model/src/meta/registry.rs"), encoding="utf-8").read()
    found = re.findall(r'id: "(K[A-Z]{3})",.*?latitude: (-?[\d.]+),\s*longitude: (-?[\d.]+)', text, re.S)
    return {s: (float(lo), float(la)) for s, la, lo in found}


def day_of(minute):
    return stratify.convective_day(dt.datetime(1970, 1, 1) + dt.timedelta(minutes=minute))


def consulted_dates(commit):
    """Convective days that anything in the repository at `commit` names: the corpus, and every
    date of the draw's year in source, tests or notes. A date alone may be of an evening that
    belongs to the day before, so both go. Whole days go, not radar-days: one outbreak crosses
    many radars."""
    out = subprocess.run(["git", "grep", "-hIoE", r"20[0-9]{2}[-/]?[01][0-9][-/]?[0-3][0-9]", commit],
                         cwd=REPO, capture_output=True, text=True, check=True).stdout
    days = set()
    for text in set(out.split()):
        digits = re.sub(r"\D", "", text.split(":")[-1])
        try:
            d = dt.datetime.strptime(digits, "%Y%m%d")
        except ValueError:
            continue
        days |= {d.strftime("%Y-%m-%d"), (d - dt.timedelta(days=1)).strftime("%Y-%m-%d")}
    return days


def draw_windows(events, tornadoes, sites, excluded, settings):
    """{design: [window]}, and how many each was drawn from. No radar-day is drawn twice."""
    reach = settings["range_km"]
    by_day, tornado_days = collections.defaultdict(list), set()
    for r in events:
        for s, pos in sites.items():
            if ground_km(pos, r["b"]) <= reach or (r["kind"] == "Tornado" and ground_km(pos, r["e"]) <= reach):
                by_day[(s, day_of(r["t0"]))].append(r)
                if r["kind"] == "Tornado":
                    tornado_days.add((s, day_of(r["t0"])))
    # The record ends where its last month does.
    first, last = min(d for _, d in by_day), max(d for _, d in by_day)
    every, d = [], dt.datetime.strptime(first, "%Y-%m-%d")
    while d.strftime("%Y-%m-%d") <= last:
        every += [(s, d.strftime("%Y-%m-%d")) for s in sites]
        d += dt.timedelta(days=1)
    nearest = {}
    for t in tornadoes:
        s = min(sites, key=lambda s: (ground_km(sites[s], t["b"]), s))
        nearest[t["ids"][0]] = (s, ground_km(sites[s], t["b"]))

    def tornado_pool(keep):
        return sorted((nearest[t["ids"][0]][0], day_of(t["t0"]), t["t0"], t["ids"][0]) for t in tornadoes
                      if nearest[t["ids"][0]][1] <= reach and keep(t, nearest[t["ids"][0]][1]))

    pools = {
        "severe": lambda: sorted(by_day),
        "quiet": lambda: sorted(set(every) - set(by_day)),
        "nontornadic": lambda: sorted(k for k, v in by_day.items() if k not in tornado_days
                                      and len(v) >= settings["nontornadic_min_reports"]),
        "qlcs": lambda: tornado_pool(lambda t, km: t["type"] == "qlcs"),
        "supercell": lambda: tornado_pool(lambda t, km: t["type"] == "supercell"),
        "distant": lambda: tornado_pool(lambda t, km: km >= settings["distant_min_km"]),
        "weak": lambda: tornado_pool(lambda t, km: rating(t["ef"]) < 2 and km < settings["weak_max_km"]),
    }
    by_id = {t["ids"][0]: t for t in tornadoes}
    used, drawn, sizes = set(), {}, {}
    for design, n, before, _ in settings["designs"]:
        pool = [k for k in pools[design]() if k[1] not in excluded]
        rng = random.Random(f"{settings['seed']}:{design}")
        rng.shuffle(pool)
        sizes[design] = {"pool": len(pool), "days": len({k[1] for k in pool})}
        picks, per_day = [], collections.Counter()
        for k in pool:
            if len(picks) == n:
                break
            if k[:2] in used or per_day[k[1]] >= settings.get("windows_a_day", n):
                continue
            if design == "quiet":
                noon = dt.datetime.strptime(k[1], "%Y-%m-%d") + dt.timedelta(hours=12)
                start, about, event = epoch_min(noon) + rng.randrange(1440), "no severe report", None
            else:
                event = by_id[k[3]] if len(k) == 4 else rng.choice(sorted(by_day[k], key=lambda r: (r["t0"], r["id"])))
                start = event["t0"] - before
                about = (f"{event['ef']} {event['type']}, {ground_km(sites[k[0]], event['b']):.0f} km"
                         if event["kind"] == "Tornado" else f"{event['kind']}, {len(by_day[k])} severe reports")
            # A window that opens before 12Z for an event after it touches the day before as well.
            touched = {(k[0], day_of(start)), k[:2]}
            if touched & used or day_of(start) in excluded:
                continue
            used |= touched
            per_day[k[1]] += 1
            at = dt.datetime(1970, 1, 1) + dt.timedelta(minutes=start)
            picks.append({"window": f"{k[0]} {at:%Y-%m-%d %H:%M}", "about": about,
                          "event": event and event["id"], "type": event["type"] if event else "none",
                          "basis": event["basis"] if event else "", "quote": event["quote"] if event else ""})
        drawn[design] = sorted(picks, key=lambda p: p["window"])
        sizes[design]["drawn"] = len(picks)
    return drawn, sizes


def detector_digests():
    """What is frozen: the source of every file a marker rule lives in, and of what feeds it."""
    with open(os.path.join(HERE, "provenance.json"), encoding="utf-8") as f:
        p = json.load(f)
    files = {p["rules"][r]["file"] for r in p["detectors"][MARKER]}
    # The app's settings are more than detectors: its rules are held by their text instead.
    files -= {"crates/hookecho/src/settings.rs"}
    files |= {f"crates/wxdata/src/{n}.rs" for n in
              ("azshear", "dealias", "low_passes", "rotation", "rotation_objects", "near_flow", "detverify",
               "detbaseline", "storm_history", "celltrack")}
    out = {}
    for f in sorted(files):
        with open(os.path.join(REPO, f), "rb") as fh:
            out[f] = hashlib.sha256(fh.read()).hexdigest()
    rules = {}
    for r in p["detectors"][MARKER]:
        rule = p["rules"][r]
        with open(os.path.join(REPO, rule["file"]), encoding="utf-8") as fh:
            if rule["text"] not in fh.read():
                sys.exit(f"{r}: {rule['file']} no longer has {rule['text']!r}")
        rules[r] = rule["text"]
    return {"files": out, "rules": rules, "switches": stratify.SHIPPED}


def manifest_digest(directory=None):
    directory = directory or OUT
    h = hashlib.sha256()
    for path in sorted(glob.glob(os.path.join(directory, "backtest-*.txt")) + [os.path.join(directory, "labels.csv")]):
        with open(path, "rb") as f:
            h.update(f.read())
    return h.hexdigest()


def check_frozen():
    with open(os.path.join(OUT, "protocol.json"), encoding="utf-8") as f:
        p = json.load(f)
    for name, now in (("settings", json.loads(json.dumps(SETTINGS))), ("detector", detector_digests()),
                      ("manifests_sha256", manifest_digest())):
        if p[name] != now:
            sys.exit(f"{name} changed since the protocol was frozen: these windows no longer test "
                     "what they were drawn for. Draw a new, unconsulted set.")
    return p


def draw(_args):
    if os.path.exists(os.path.join(OUT, "protocol.json")):
        sys.exit(f"{OUT}/protocol.json exists: a protocol is drawn once")
    commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=REPO, capture_output=True, text=True,
                            check=True).stdout.strip()
    events, unplaced, edition = read_events(SETTINGS["year"])
    tornadoes, excluded = join_counties(events), consulted_dates(commit)
    drawn, sizes = draw_windows(events, tornadoes, radars(), excluded, SETTINGS)
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, "labels.csv"), "w", encoding="utf-8", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["design", "window", "storm_events_id", "storm_type", "basis", "words"])
        for design, picks in drawn.items():
            w.writerows([design, p["window"], p["event"] or "", p["type"], p["basis"], p["quote"]] for p in picks)
    for design, picks in drawn.items():
        with open(os.path.join(OUT, f"backtest-{design}.txt"), "w", encoding="utf-8", newline="\n") as f:
            f.write(f"# Held out for the tornado marker: design `{design}` of scripts/verification/holdout.py,\n"
                    f"# {len(picks)} of {sizes[design]['pool']}. Reading its results to choose a rule ends that.\n")
            f.writelines(f"{p['window']}   # {p['about']}\n" for p in picks)
    year = str(SETTINGS["year"])
    record = {
        "schema": 1, "settings": SETTINGS, "drawn_at_commit": commit, "storm_events_file": edition,
        "severe_rows_without_a_place": dict(sorted(unplaced.items())),
        "tornado_rows": sum(r["kind"] == "Tornado" for r in events), "tornadoes": len(tornadoes),
        "excluded_convective_days_of_the_year": sorted(d for d in excluded if d.startswith(year)),
        "excluded_convective_days": len(excluded), "designs": sizes,
        "detector": detector_digests(), "manifests_sha256": manifest_digest(),
    }
    with open(os.path.join(OUT, "protocol.json"), "w", encoding="utf-8", newline="\n") as f:
        f.write(json.dumps(record, indent=1) + "\n")
    print(json.dumps(sizes, indent=1))


# --- the run ----------------------------------------------------------------------------------------

def run(args):
    check_frozen()
    binary = os.path.join(REPO, "target", "release", "hookecho")
    with open(binary, "rb") as f:
        digest = hashlib.sha256(f.read()).hexdigest()
    os.makedirs(args.exports, exist_ok=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("HOOKECHO_")}
    env.update(HOOKECHO_BACKTEST_HRRR="1", HOOKECHO_BACKTEST_SAILS="1")
    for design, _, _, volumes in SETTINGS["designs"]:
        lines = stratify.read_manifest(os.path.join(OUT, f"backtest-{design}.txt"))
        jobs, cache = [], os.path.abspath(os.path.join(args.exports, f"cache-{design}"))
        for i in range(args.jobs):
            part = os.path.join(args.exports, f"{design}-{i}")
            mine = lines[i::args.jobs]
            if not mine or os.path.exists(os.path.join(part, "windows.json")):
                continue
            manifest = part + ".txt"
            with open(manifest, "w", encoding="utf-8") as f:
                f.writelines(f"{w}\n" for w in mine)
            with open(part + ".log", "w") as log:
                jobs.append((part, subprocess.Popen(
                    [binary, "--headless-backtest-file", manifest, str(volumes), "--export", part], cwd=REPO,
                    env={**env, "HOOKECHO_BACKTEST_CACHE": cache}, stdout=log, stderr=subprocess.STDOUT)))
        for part, job in jobs:
            print(f"{part}: exit {job.wait()}", flush=True)
        shutil.rmtree(cache, ignore_errors=True)  # several GB a design
    with open(os.path.join(args.exports, "binary.json"), "w", encoding="utf-8") as f:
        json.dump({"sha256": digest}, f)


def lost_requests(left_out):
    """The windows left out only because a request got no answer. Nothing about the marker or the
    truth decides that, so they may be run again; a radar without data that day stays out."""
    return [w for w, why in left_out if "error sending request" in why]


def retry(args):
    """Run the windows of [`lost_requests`] once more, with the program that ran the rest."""
    check_frozen()
    binary = os.path.join(REPO, "target", "release", "hookecho")
    with open(binary, "rb") as f, open(os.path.join(args.exports, "binary.json"), encoding="utf-8") as g:
        if hashlib.sha256(f.read()).hexdigest() != json.load(g)["sha256"]:
            sys.exit("target/release/hookecho is not the program that ran the other windows")
    env = {k: v for k, v in os.environ.items() if not k.startswith("HOOKECHO_")}
    env.update(HOOKECHO_BACKTEST_HRRR="1", HOOKECHO_BACKTEST_SAILS="1")
    for design, _, _, volumes in SETTINGS["designs"]:
        manifest = stratify.read_manifest(os.path.join(OUT, f"backtest-{design}.txt"))
        lost, part = [], os.path.join(args.exports, f"{design}-retry")
        for export in sorted(glob.glob(os.path.join(args.exports, f"{design}-[0-9]*", "windows.json"))):
            lost += lost_requests(stratify.load_export(os.path.dirname(export), manifest)[2])
        if not lost or os.path.exists(os.path.join(part, "windows.json")):
            continue
        with open(part + ".txt", "w", encoding="utf-8") as f:
            f.writelines(f"{w}\n" for w in lost)
        cache = os.path.abspath(os.path.join(args.exports, f"cache-{design}"))
        with open(part + ".log", "w") as log:
            code = subprocess.call([binary, "--headless-backtest-file", part + ".txt", str(volumes), "--export", part],
                                   cwd=REPO, env={**env, "HOOKECHO_BACKTEST_CACHE": cache}, stdout=log,
                                   stderr=subprocess.STDOUT)
        print(f"{part}: {len(lost)} window(s), exit {code}", flush=True)
        shutil.rmtree(cache, ignore_errors=True)


# --- the score --------------------------------------------------------------------------------------

def kaplan_meier_median(leads):
    """Median lead of (lead, censored) pairs, a censored one being known only to be at least that
    long; None when more than half are longer than could be seen."""
    alive, survival = len(leads), 1.0
    for lead in sorted({x for x, _ in leads}):
        events = sum(1 for x, c in leads if x == lead and not c)
        if events:
            survival *= 1 - events / alive
            if survival <= 0.5:
                return lead
        alive -= sum(1 for x, _ in leads if x == lead)
    return None


def score_window(w, tornadoes, site, settings, keep):
    """One window's counts and per-tornado outcomes for one tier. `w` is a stratify window."""
    scans = sorted(w["scanned"])
    first, last = scans[0], scans[-1]
    marks = [{"m": int(r["minute"]), "p": (float(r["lon"]), float(r["lat"])), "track": r["track_id"],
              "reported": bool(r["matched_truths"])} for r in w["rows"] if r["detector"] == MARKER and keep(r)]
    near = [t for t in tornadoes if t["t0"] - 60 <= last and t["t1"] + 60 >= first]
    out = collections.Counter(windows=1)
    hours = stratify.scanned_hours(scans)
    tracks = collections.defaultdict(set)
    for k in marks:
        verified = any(on_tornado(k["m"], k["p"], t) for t in near)
        out["detections"] += 1
        out["false"] += not verified and not k["reported"]
        out["only_reported"] += not verified and k["reported"]
        if k["track"]:
            tracks[k["track"]].add("true" if verified else "reported" if k["reported"] else "false")
        else:
            out["trackless"] += 1
    # A marker or track that only an unrecorded report supports is neither true nor false: it is
    # in no ratio's numerator or denominator.
    out["judged"] = out["detections"] - out["only_reported"]
    out["episodes"] = len(tracks)
    out["only_reported_episodes"] = sum("reported" in v and "true" not in v for v in tracks.values())
    out["judged_episodes"] = out["episodes"] - out["only_reported_episodes"]
    out["false_episodes"] = sum(v == {"false"} for v in tracks.values())
    outcomes = []
    for t in near:
        km = ground_km(site, t["b"])
        if min(km, ground_km(site, t["e"])) > settings["range_km"]:
            continue
        # On the ground at some moment the radar was looking at the storm.
        if not any(t["t0"] - 5 <= m <= t["t1"] + 5 for m in scans):
            out["not_scanned"] += t["t0"] <= last and t["t1"] >= first
            continue
        hits = [k for k in marks if on_tornado(k["m"], k["p"], t)]
        o = {"ids": t["ids"], "ef": t["ef"], "type": t["type"], "range_km": round(km, 1), "found": bool(hits),
             "room": t["t0"] - first, "lead": None, "censored": False, "track_lead": None, "track_censored": False}
        if hits:
            seen = min(k["m"] for k in hits)
            o["lead"] = t["t0"] - seen
            o["censored"] = seen == first or o["lead"] >= settings["match_min"]
            on = {k["track"] for k in hits if k["track"]}
            early = min([k["m"] for k in marks if k["track"] in on] + [seen])
            o["track_lead"], o["track_censored"] = t["t0"] - early, early == first
        outcomes.append(o)
    # How often the backtest's own truths say one tornado: several each, or none in the record.
    said, unknown = collections.Counter(), 0
    for truth in w["truths"].values():
        if truth["kind"] not in stratify.TORNADO_KINDS:
            continue
        p = truth.get("lon"), truth.get("lat")
        match = next((t["ids"][0] for t in near if None not in p and on_tornado(truth["minute"], p, t)), None)
        said[match] += 1
    unknown = said.pop(None, 0)
    out["truth_rows"] = sum(said.values()) + unknown
    out["duplicate_truth_rows"] = sum(n - 1 for n in said.values())
    out["truth_rows_without_a_tornado"] = unknown
    return out, hours, outcomes


def with_interval(days, value, supported, key, settings):
    """{value, ci95, method}: a bootstrap over convective days, or an exact interval when every day
    agrees and a bootstrap could only repeat it. Days that hold none of what is measured say
    nothing of how much it varies, so they do not count toward the fewest an interval needs."""
    v = value(days)
    n = len(days)
    holding = sum(supported([d])[1] > 0 for d in days)
    if v is None:
        return {"value": None, "ci95": None, "method": "undefined"}
    k, of, rate = supported(days)
    if rate and k == 0:
        return {"value": 0.0, "ci95": [0.0, 3.689 / of], "method": "poisson"}
    if not rate and k in (0, of):
        return {"value": v, "ci95": stratify.wilson(k, of), "method": "wilson"}
    if holding < stratify.MIN_DAYS:
        return {"value": v, "ci95": None, "method": "too_few_days"}
    draws = stratify.resamples(n, f"marker-holdout:{key}:{n}", settings["bootstrap_replicates"])
    ci = stratify.interval([value([d for d, c in zip(days, w) for _ in range(c)]) for w in draws])
    if ci and ci[0] == ci[1]:
        ci = None  # one day has all of them, so resampling days only repeats it
    return {"value": v, "ci95": ci, "method": "bootstrap" if ci else "unstable"}


def summarise(windows, key, settings):
    """The figures of one stratum. `windows` is [(day, counts, hours, outcomes)]."""
    by_day = collections.defaultdict(lambda: {"c": collections.Counter(), "h": 0.0, "o": []})
    for day, counts, hours, outcomes in windows:
        by_day[day]["c"].update(counts)
        by_day[day]["h"] += hours
        by_day[day]["o"] += outcomes
    days = [by_day[d] for d in sorted(by_day)]
    c = sum((d["c"] for d in days), collections.Counter())
    outcomes = [o for d in days for o in d["o"]]

    def share(yes, of, name):
        def count(ds):
            return sum(yes(o) for d in ds for o in d["o"] if of(o)), sum(1 for d in ds for o in d["o"] if of(o))
        return with_interval(days, lambda ds: stratify.ratio(*count(ds)), lambda ds: (*count(ds), False),
                             f"{key}:{name}", settings)

    def fraction(a, b, name):
        def count(ds):
            return sum(d["c"][a] for d in ds), sum(d["c"][b] for d in ds)
        return with_interval(days, lambda ds: stratify.ratio(*count(ds)), lambda ds: (*count(ds), False),
                             f"{key}:{name}", settings)

    def per_hour(a, name):
        def count(ds):
            return sum(d["c"][a] for d in ds), sum(d["h"] for d in ds)
        return with_interval(days, lambda ds: stratify.ratio(*count(ds)), lambda ds: (*count(ds), True),
                             f"{key}:{name}", settings)

    found = [o for o in outcomes if o["found"]]
    # Two radars' windows may watch one tornado: `tornadoes` counts it once for each.
    distinct = {tuple(o["ids"]) for o in outcomes}
    fresh = [o for o in found if o["room"] > 0]
    out = {
        "windows": c["windows"], "days": len(days), "radar_hours": round(sum(d["h"] for d in days), 2),
        "tornadoes": len(outcomes), "found": len(found), "tornadoes_not_scanned": c["not_scanned"],
        "distinct_tornadoes": len(distinct), "distinct_found": len({tuple(o["ids"]) for o in found}),
        "detections": c["detections"], "false": c["false"], "only_reported": c["only_reported"],
        "episodes": c["episodes"], "false_episodes": c["false_episodes"],
        "only_reported_episodes": c["only_reported_episodes"], "trackless": c["trackless"],
        "pod": share(lambda o: o["found"], lambda o: True, "pod"),
        "far_per_scan": fraction("false", "judged", "far"),
        "far_per_episode": fraction("false_episodes", "judged_episodes", "far-episode"),
        "false_per_hour": per_hour("false", "false-hour"),
        "false_episodes_per_hour": per_hour("false_episodes", "episode-hour"),
        "lead": {
            "found_with_scans_before": len(fresh),
            "censored": sum(o["censored"] for o in fresh),
            "median_min": kaplan_meier_median([(o["lead"], o["censored"]) for o in fresh]),
            "track_censored": sum(o["track_censored"] for o in fresh),
            "track_median_min": kaplan_meier_median([(o["track_lead"], o["track_censored"]) for o in fresh]),
        },
        "warned": {},
        "truth_rows": c["truth_rows"], "duplicate_truth_rows": c["duplicate_truth_rows"],
        "truth_rows_without_a_tornado": c["truth_rows_without_a_tornado"],
    }
    for step in settings["lead_steps_min"]:
        # Of the tornadoes watched for that long beforehand, missed ones included: no lead is
        # invented for them and none is censored.
        def of(o, step=step):
            return o["room"] >= step
        out["warned"][str(step)] = {
            "eligible": sum(map(of, outcomes)),
            **share(lambda o, step=step: o["found"] and o["track_lead"] >= step, of, f"warned-{step}")}
    return out


def pod_bounds(found, tornadoes, unscored):
    """[lowest, highest] POD had the windows with no data been run, each of which was opened for
    one tornado: all of those missed, then all of them found."""
    n = tornadoes + unscored
    return [found / n, (found + unscored) / n] if n else None


def score(args):
    protocol = check_frozen()
    sites = radars()
    events, _, edition = read_events(SETTINGS["year"])
    if edition != protocol["storm_events_file"]:
        sys.exit(f"scored against {edition}, drawn from {protocol['storm_events_file']}")
    tornadoes = join_counties(events)
    with open(os.path.join(OUT, "labels.csv"), encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    labels = {(r["design"], r["window"]): r["storm_type"] for r in rows}
    first_ids = {i for t in tornadoes for i in t["ids"]}
    targets = {(r["design"], r["window"]) for r in rows if r["storm_events_id"] in first_ids}
    tiers = {"any tier": lambda r: True, "Likely and up": lambda r: r["tier"] != stratify.POSSIBLE}
    results, coverage, per_window = [], {}, []
    for design, _, _, volumes in SETTINGS["designs"]:
        manifest = stratify.read_manifest(os.path.join(OUT, f"backtest-{design}.txt"))
        windows, left_out, ran = [], [], []
        for part in sorted(glob.glob(os.path.join(args.exports, f"{design}-*", "windows.json"))):
            config, got, out, _ = stratify.load_export(os.path.dirname(part), manifest)
            if {k: config.get(k) for k in stratify.SHIPPED} != stratify.SHIPPED or config["volumes"] != volumes:
                sys.exit(f"{part}: not run with the shipped switches and {volumes} volumes")
            windows, left_out = windows + got, left_out + out
            ran += [w["requested"] for w in got] + [w for w, _ in out]
        done = {w["requested"] for w in windows}  # some of them on the second try
        left_out = [(w, why) for w, why in dict(left_out).items() if w not in done]
        windows, dropped = stratify.drop_overlaps([{**w, "manifest": design} for w in windows])
        coverage[design] = {
            "windows": len(manifest), "scored": len(windows), "left_out": sorted(left_out),
            "not_run": sorted(set(manifest) - set(ran)), "overlapping": dropped,
            "short_of_volumes": sum(len(set(w["scanned"])) < volumes for w in windows),
            "no_dual_pol": sum(not w["dual_pol_volumes"] for w in windows),
            "hrrr_hours": [sum((w["hrrr_hours"] or [0, 0])[i] for w in windows) for i in (0, 1)],
            "survey_query_failed": sum(bool(w["survey_error"]) for w in windows),
            # Tornadoes a window was opened for that nothing here says were found or missed.
            "tornadoes_unscored": sum((design, w) in targets
                                      for w in set(manifest) - {w["requested"] for w in windows}),
        }
        for tier, keep in tiers.items():
            scored = []
            for w in windows:
                site = w["requested"][:4]
                day = stratify.convective_day(stratify.parse_window(w["requested"]))
                counts, hours, outcomes = score_window(w, tornadoes, sites[site], SETTINGS, keep)
                scored.append((labels[(design, w["requested"])], (day, counts, hours, outcomes)))
                if tier == "any tier":
                    per_window.append({"design": design, "window": w["requested"], "hours": round(hours, 3),
                                       **counts, "tornadoes": outcomes})
            strata = {("all", "all"): [s for _, s in scored]}
            for kind in sorted({t for t, _ in scored}):
                strata[("window storm type", kind)] = [s for t, s in scored if t == kind]
            for by, name in (("tornado storm type", "type"), ("rating", "ef")):
                for value in sorted({o[name] for _, s in scored for o in s[3]}):
                    strata[(by, value)] = [(d, c, h, [o for o in os_ if o[name] == value]) for _, (d, c, h, os_) in scored]
            for lo, hi, band in stratify.BANDS:
                strata[("tornado range", band)] = [
                    (d, c, h, [o for o in os_ if lo <= o["range_km"] < hi]) for _, (d, c, h, os_) in scored]
            for (by, value), rows in strata.items():
                r = summarise(rows, f"{design}:{tier}:{by}:{value}", SETTINGS)
                if by == "all":
                    r["pod_bounds"] = pod_bounds(r["found"], r["tornadoes"], coverage[design]["tornadoes_unscored"])
                results.append({"design": design, "tier": tier, "by": by, "stratum": value, **r})
    with open(os.path.join(args.exports, "binary.json"), encoding="utf-8") as f:
        binary = json.load(f)["sha256"]
    report = {"schema": 1, "protocol_sha256": manifest_digest(), "binary_sha256": binary, "coverage": coverage,
              "results": results, "windows": per_window}
    for name, text in (("results.json", stratify.to_json(report)), ("results.md", to_markdown(report))):
        with open(os.path.join(OUT, name), "w", encoding="utf-8", newline="\n") as f:
            f.write(text)


MARK = {"wilson": "†", "poisson": "†", "too_few_days": " (no CI)", "unstable": " (no CI)"}


def cell(m):
    if m["value"] is None:
        return "—"
    ci = f" [{m['ci95'][0]:.2f}, {m['ci95'][1]:.2f}]" if m["ci95"] else ""
    return f"{m['value']:.2f}{ci}{MARK.get(m['method'], '')}"


def bounds(b):
    return "—" if b is None else f"{b[0]:.2f} to {b[1]:.2f}"


def lead_cell(median, found):
    return "—" if not found else ("longer than seen" if median is None else str(median))


def to_markdown(report):
    out = ["<!-- Generated by scripts/verification/holdout.py; do not edit. -->", "",
           "# The shipped tornado marker on unseen events: tables", "",
           "95% intervals: bootstrap over convective days. † Wilson or Poisson where every day agrees, which "
           "ignores that a day's storms are alike. (no CI): under five days hold any of what is measured. — undefined. "
           "Designs are never pooled.", "", "## Coverage", "",
           "| Design | Windows | Scored | Left out | Not run | Overlapping | Short of volumes | No dual-pol | HRRR hours "
           "| Survey query failed | Tornadoes with no data |", "|" + "---|" * 11]
    for d, c in report["coverage"].items():
        out.append(f"| {d} | {c['windows']} | {c['scored']} | {len(c['left_out'])} | {len(c['not_run'])} | "
                   f"{len(c['overlapping'])} | {c['short_of_volumes']} | {c['no_dual_pol']} | "
                   f"{c['hrrr_hours'][0]}/{c['hrrr_hours'][1]} | {c['survey_query_failed']} | "
                   f"{c['tornadoes_unscored']} |")
    whole = [r for r in report["results"] if r["by"] == "all"]
    for tier in ("any tier", "Likely and up"):
        out += ["", f"## Marker, {tier}", "",
                "A tornado watched from two radars counts once for each; the distinct ones are beside. POD if no "
                "data: with every tornado whose window had no data missed, then found. FAR leaves out markers and "
                "tracks only an unrecorded report supports.", "",
                "| Design | Windows / days | Radar-hours | Tornadoes found | Distinct | POD | POD if no data "
                "| Markers false / judged | FAR, per marker | Tracks false / judged | FAR, per track "
                "| False markers /h | False tracks /h |", "|" + "---|" * 13]
        for r in (r for r in whole if r["tier"] == tier):
            out.append(f"| {r['design']} | {r['windows']} / {r['days']} | {r['radar_hours']:.1f} | "
                       f"{r['found']} / {r['tornadoes']} | {r['distinct_found']} / {r['distinct_tornadoes']} | "
                       f"{cell(r['pod'])} | {bounds(r['pod_bounds'])} | "
                       f"{r['false']} / {r['detections'] - r['only_reported']} | {cell(r['far_per_scan'])} | "
                       f"{r['false_episodes']} / {r['episodes'] - r['only_reported_episodes']} | "
                       f"{cell(r['far_per_episode'])} | {cell(r['false_per_hour'])} | "
                       f"{cell(r['false_episodes_per_hour'])} |")
    out += ["", "## Lead, any tier", "",
            "Warned N min: of every tornado watched for at least that long before it began, missed ones included, the "
            "share whose marker track (one that verified on it) was already drawn by then. Medians are of found "
            "tornadoes only, by Kaplan-Meier. Censored: the marker was there on the first scan, or at the "
            "15-minute limit of a match.", "",
            "| Design | " + " | ".join(f"Warned {s} min (of)" for s in SETTINGS["lead_steps_min"])
            + " | Median, matched (n, censored) | Median, whole track (censored) |",
            "|" + "---|" * (len(SETTINGS["lead_steps_min"]) + 3)]
    for r in (r for r in whole if r["tier"] == "any tier" and r["tornadoes"]):
        lead, n = r["lead"], r["lead"]["found_with_scans_before"]
        steps = " | ".join(f"{cell(v)} ({v['eligible']})" for v in r["warned"].values())
        out.append(f"| {r['design']} | {steps} | {lead_cell(lead['median_min'], n)} ({n}, {lead['censored']}) | "
                   f"{lead_cell(lead['track_median_min'], n)} ({lead['track_censored']}) |")
    out += ["", "## Truth", "",
            "| Design | Tornadoes in the record | Down but between scans | Report and survey rows | Repeats of a tornado "
            "already counted | Rows on no recorded tornado | Markers only such a row supports |", "|" + "---|" * 7]
    for r in (r for r in whole if r["tier"] == "any tier"):
        out.append(f"| {r['design']} | {r['tornadoes']} | {r['tornadoes_not_scanned']} | {r['truth_rows']} | "
                   f"{r['duplicate_truth_rows']} | {r['truth_rows_without_a_tornado']} | {r['only_reported']} |")
    for by, title in (("tornado storm type", "POD by the tornado's storm type"), ("rating", "POD by rating"),
                      ("tornado range", "POD by range")):
        out += ["", f"## {title}, any tier", "", "| Design | Stratum | Found / tornadoes | POD |", "|---|---|---|---|"]
        out += [f"| {r['design']} | {r['stratum']} | {r['found']} / {r['tornadoes']} | {cell(r['pod'])} |"
                for r in report["results"] if r["by"] == by and r["tier"] == "any tier" and r["tornadoes"]]
    out += ["", "## False alarms by the storm type of the window's event, any tier", "",
            "| Design | Storm type | Windows | Radar-hours | False markers | False markers /h | False tracks /h |",
            "|" + "---|" * 7]
    out += [f"| {r['design']} | {r['stratum']} | {r['windows']} | {r['radar_hours']:.1f} | {r['false']} | "
            f"{cell(r['false_per_hour'])} | {cell(r['false_episodes_per_hour'])} |"
            for r in report["results"] if r["by"] == "window storm type" and r["tier"] == "any tier"]
    return "\n".join(out) + "\n"


def main():
    global SETTINGS, OUT
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--design", help="a directory with the design.json of another set")
    sub = p.add_subparsers(dest="what", required=True)
    sub.add_parser("draw").set_defaults(go=draw)
    r = sub.add_parser("run")
    r.add_argument("exports")
    r.add_argument("jobs", nargs="?", type=int, default=4)
    r.set_defaults(go=run)
    t = sub.add_parser("retry")
    t.add_argument("exports")
    t.set_defaults(go=retry)
    s = sub.add_parser("score")
    s.add_argument("exports")
    s.set_defaults(go=score)
    args = p.parse_args()
    if args.design:
        OUT = os.path.abspath(args.design)
        with open(os.path.join(OUT, "design.json"), encoding="utf-8") as f:
            SETTINGS = json.load(f)
    args.go(args)


if __name__ == "__main__":
    main()

"""Stratified detector verification: POD, FAR, CSI, false alarms per radar-hour and lead time, by
distance and storm type, with sample counts and uncertainty, development events kept apart from
held-out ones and every missing piece of truth counted.

    HOOKECHO_BACKTEST_HRRR=1 HOOKECHO_BACKTEST_SAILS=1 \\
        hookecho --headless-backtest-file docs/backtest-sample-2020.txt --export EXPORTS/sample-2020
    python scripts/verification/stratify.py EXPORTS/* --json OUT.json --markdown OUT.md

Each export directory is named after its manifest (`sample-2020` for docs/backtest-sample-2020.txt)
and holds the `candidates.csv` and `windows.json` one run wrote. Those two switches are what the app
ships with; other settings are scored too, but flagged. Nothing here runs or changes a detector.

What is counted (`stats`):
- POD: truths found / truths. A truth is a report or a surveyed path, as the backtest matches
  them (10 km, 15 minutes), so a tornado both reported and surveyed counts more than once.
- FAR: detections matching no truth / detections, one a marker a scan.
- CSI: found / (truths + false detections): the backtest's own definition (`detverify::Score`).
- False alarms per radar-hour, and false *episodes* (tracks none of whose detections matched) for
  detectors that carry a track. Hours are the time actually scanned: a gap between volumes counts
  for at most GAP_CAP_MIN, so an archive outage is not radar time.
- Lead: truth time minus the earliest matching detection. It cannot exceed the matching window, nor
  the time scanned before the truth, so the median is also given over the truths with a full window
  of scanning before them.

Distance: a truth is placed by its own range and a detection by its own, so a band's POD and FAR are
about that band; hours are all hours, since every scan covers every band. Storm type is a window's
label from storm_types.csv, `unlabelled` without one.

Uncertainty: 95% percentile bootstrap over convective days (12Z-12Z, all radars together), since
detections, truths and neighbouring radars within a day are not independent. Where every day agrees
(0 or 100%) a bootstrap has no width, so a Wilson interval (ratios) or exact Poisson bound (zero
false alarms) stands in, and says so; both ignore clustering, so are too narrow. No bootstrap interval
is given where under MIN_DAYS days hold any of what the statistic is a share or median of.

Development and held-out: provenance.json records which manifests each shipped rule was chosen on.
A window is held out for a detector only if none of its rules consulted its manifest, and no
consulted manifest has the same radar and convective day. Sampling designs are never pooled: a
random severe day, a random tornado and a hand-picked case have different base rates.

Pure Python, no numpy. The same inputs give the same bytes, in any argument order.
"""

import argparse
import bisect
import collections
import csv
import datetime as dt
import hashlib
import json
import math
import os
import random
import re
import statistics
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
BANDS = [(0, 30, "0-30 km"), (30, 60, "30-60 km"), (60, 100, "60-100 km"),
         (100, 150, "100-150 km"), (150, math.inf, "150+ km")]
GAP_CAP_MIN = 15
REPLICATES = 1000
MIN_DAYS = 5
SHIPPED = {"hrrr": True, "sails": True, "early_lift": False, "debris_cut": False}
POSSIBLE = "Tornado possible"
TORNADO_KINDS = {"tornado_report", "tornado_survey"}
TRACKED = {"tornado_marker", "tornado_fusion"}  # the detectors whose rows carry a storm track

# Operating points: what the app shows or alerts on by default, and the original pipeline beside it.
POINTS = [
    ("marker, any tier", "tornado_marker", lambda r: True),
    ("marker, Likely+", "tornado_marker", lambda r: r["tier"] != POSSIBLE),
    ("fusion score >= 0.3", "tornado_fusion", lambda r: float(r["final_score"]) >= 0.3),
    ("fusion score >= 0.6", "tornado_fusion", lambda r: float(r["final_score"]) >= 0.6),
    ("original ID, any tier", "tornado_id", lambda r: True),
    # The tier the app draws: a debris signature raises it at scores under 0.6 ...
    ("original ID, Likely+", "tornado_id", lambda r: r["tier"] != POSSIBLE),
    # ... which scripts/fusion/markers.py, and so detectionplan.md, leave out.
    ("original ID >= 0.6", "tornado_id", lambda r: float(r["final_score"]) >= 0.6),
    ("rotation >= 0.5", "rotation", lambda r: float(r["final_score"]) >= 0.5),
    ("debris >= 0.6", "debris", lambda r: float(r["final_score"]) >= 0.6),
    ("hail POSH >= 0.5", "hail", lambda r: float(r["final_score"]) >= 0.5),
]


# --- inputs ---------------------------------------------------------------------------------------

def parse_window(key):
    return dt.datetime.strptime(key[5:], "%Y-%m-%d %H:%M")


def convective_day(t):
    return (t - dt.timedelta(hours=12)).strftime("%Y-%m-%d")


def read_manifest(path):
    out = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            fields = line.split("#")[0].split()
            if len(fields) == 3:
                out.append(" ".join(fields))
    return out


def load_storm_types(path):
    with open(path, encoding="utf-8") as f:
        rows = csv.DictReader(line for line in f if not line.startswith("#"))
        out = {}
        for r in rows:
            if r["window"] in out:
                raise ValueError(f"{r['window']} is labelled twice")
            out[r["window"]] = r["storm_type"]
    return out


def consulted_manifests(provenance, detector):
    """Every manifest a rule of `detector` was chosen on, and those that hold the same events."""
    out = set()
    for rule in provenance["detectors"][detector]:
        for name in provenance["rules"][rule]["consulted"]:
            out |= set(provenance["groups"][name[1:]]) if name.startswith("@") else {name}
    unknown = out - set(provenance["manifests"])
    if unknown:
        raise ValueError(f"unknown manifests in provenance: {sorted(unknown)}")
    return out | {m for m, v in provenance["manifests"].items() if v.get("same_events_as") in out}


def load_export(directory, manifest_windows):
    """One export as (config, windows, left_out, not_run). Rows of windows that share a label (two
    manifest lines starting at the same volume) are the same rows twice, so exact copies go."""
    with open(os.path.join(directory, "windows.json"), encoding="utf-8") as f:
        doc = json.load(f)
    if doc["schema"] != 1:
        raise ValueError(f"{directory}: windows.json schema {doc['schema']} is not supported")
    rows = collections.defaultdict(dict)
    with open(os.path.join(directory, "candidates.csv"), encoding="utf-8", newline="") as f:
        for r in csv.DictReader(f):
            rows[r["event"]].setdefault(tuple(r.values()), r)
    windows, left_out = [], []
    for w in doc["windows"]:
        if w["left_out"] is not None:
            left_out.append((w["requested"], w["left_out"]))
        elif not w["scanned"]:
            left_out.append((w["requested"], "no volume decoded"))
        else:
            windows.append({**w, "rows": list(rows[w["label"]].values())})
    ran = {w["requested"] for w in doc["windows"]}
    not_run = [k for k in manifest_windows if k not in ran]
    extra = sorted(ran - set(manifest_windows))
    if extra:
        raise ValueError(f"{directory}: windows not in its manifest: {extra[:3]}")
    return doc["config"], windows, left_out, not_run


def scanned_hours(minutes):
    """Radar time (h): each volume lasts until the next, for at most GAP_CAP_MIN; the last one for
    the median of the others (5 minutes when alone, as the backtest takes it)."""
    m = sorted(minutes)
    if not m:
        return 0.0
    gaps = [min(b - a, GAP_CAP_MIN) for a, b in zip(m, m[1:])]
    return (sum(gaps) + (statistics.median(gaps) if gaps else 5)) / 60


def drop_overlaps(windows):
    """Keep the first of any windows of one radar whose scans overlap in time, so no storm, truth
    or hour is counted twice. Returns (kept, dropped as (dropped, kept) pairs)."""
    kept, dropped, last = [], [], {}
    for w in sorted(windows, key=lambda w: (w["requested"], w["manifest"])):
        site = w["requested"][:4]
        previous = last.get(site)
        if previous and min(w["scanned"]) <= max(previous["scanned"]):
            dropped.append((w["requested"], previous["requested"]))
        else:
            kept.append(w)
            last[site] = w
    return kept, dropped


# --- counting -------------------------------------------------------------------------------------

def band_of(km):
    return next((label for lo, hi, label in BANDS if km is not None and lo <= km < hi), "unknown")


def count_window(w, detector, keep):
    """One window's counts for one operating point: {band or "all": Counter} and its leads
    [(band, lead, scanning before the truth)]."""
    hail = detector == "hail"
    truths = {i: t for i, t in w["truths"].items()
              if (t["kind"] == "hail_report" if hail else t["kind"] in TORNADO_KINDS)}
    rows = [r for r in w["rows"] if r["detector"] == detector and keep(r)]
    counts = collections.defaultdict(collections.Counter)
    first, tracks = {}, {}
    for r in rows:
        ids = [i for i in r["matched_truths"].split(";") if i in truths]
        b = band_of(float(r["range_km"]))
        for key in ("all", b):
            counts[key]["detections"] += 1
            counts[key]["false"] += not ids
        if r["track_id"]:
            t = tracks.setdefault(r["track_id"], {"hit": False, "band": b})
            t["hit"] |= bool(ids)
        minute = int(r["minute"])
        for i in ids:
            first[i] = min(first.get(i, minute), minute)
    for t in tracks.values():
        # An episode is placed where its track was first drawn.
        for key in ("all", t["band"]):
            counts[key]["episodes"] += 1
            counts[key]["false_episodes"] += not t["hit"]
    leads, start = [], min(w["scanned"])
    for i, t in sorted(truths.items()):
        b = band_of(t["range_km"])
        for key in ("all", b):
            counts[key]["truths"] += 1
            counts[key]["found"] += i in first
        if i in first:
            leads.append((b, t["minute"] - first[i], t["minute"] - start))
    return counts, leads


def usable(w, detector):
    """Whether the detector could have run on the window at all."""
    if detector == "debris":
        return w["dual_pol_volumes"] > 0
    if detector == "hail":
        return w["sounding"] is not None
    return True


# --- uncertainty ----------------------------------------------------------------------------------

def wilson(k, n, z=1.959964):
    p, d = k / n, 1 + z * z / n
    mid, half = (p + z * z / (2 * n)) / d, z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return [max(0.0, mid - half), min(1.0, mid + half)]


def resamples(n, key, replicates=REPLICATES):
    """`replicates` bootstrap draws of n clusters, as how often each was drawn. Seeded by `key`, so
    an interval does not depend on what else was computed or in what order."""
    rng = random.Random(int(hashlib.sha256(key.encode()).hexdigest()[:16], 16))
    out = []
    for _ in range(replicates):
        c = [0] * n
        for _ in range(n):
            c[int(rng.random() * n)] += 1
        out.append(c)
    return out


def percentile(xs, q):
    """Linear-interpolated quantile of sorted xs."""
    i = q * (len(xs) - 1)
    lo = math.floor(i)
    return xs[lo] + (xs[min(lo + 1, len(xs) - 1)] - xs[lo]) * (i - lo)


def interval(values):
    """The 95% percentile interval of replicate values; replicates where the statistic does not
    exist (no truths drawn, say) are left out, and more than half missing gives none."""
    xs = sorted(v for v in values if v is not None)
    if 2 * len(xs) < len(values) or not xs:
        return None
    return [percentile(xs, 0.025), percentile(xs, 0.975)]


def weighted_median(pairs, weights):
    """Median of (value, cluster) pairs sorted by value, each counted weights[cluster] times."""
    ends, total = [], 0
    for _, c in pairs:
        total += weights[c]
        ends.append(total)
    if not total:
        return None
    lo = pairs[bisect.bisect_left(ends, (total + 1) // 2)][0]
    hi = pairs[bisect.bisect_left(ends, total // 2 + 1)][0]
    return (lo + hi) / 2


def ratio(a, b):
    return a / b if b else None


def stats(days, draws, tracked=True):
    """The statistics of one stratum. `days` is one dict a convective day (counts, hours, leads),
    in order; `draws` the resamples of those days; `tracked` whether the detector has tracks."""
    names = ("truths", "found", "detections", "false", "episodes", "false_episodes", "hours")
    total = {n: sum(d[n] for d in days) for n in names}
    leads = sorted((x, i) for i, d in enumerate(days) for x, _ in d["leads"])
    full = sorted((x, i) for i, d in enumerate(days) for x, room in d["leads"] if room >= d["window"])
    formulas = {
        "pod": lambda t: ratio(t["found"], t["truths"]),
        "far": lambda t: ratio(t["false"], t["detections"]),
        "csi": lambda t: ratio(t["found"], t["truths"] + t["false"]),
        "false_per_hour": lambda t: ratio(t["false"], t["hours"]),
        "false_episodes_per_hour": lambda t: ratio(t["false_episodes"], t["hours"]),
    }
    sparse = {n: [(i, d[n]) for i, d in enumerate(days) if d[n]] for n in names}
    boot = {m: [] for m in (*formulas, "median_lead_min", "median_lead_full_min")}
    # The days a statistic rests on: resampling one day with tornadoes among fifty without says
    # nothing of how much its POD varies.
    support = {
        "pod": sum(d["truths"] > 0 for d in days), "far": sum(d["detections"] > 0 for d in days),
        "csi": sum(d["truths"] + d["false"] > 0 for d in days),
        "false_per_hour": len(days), "false_episodes_per_hour": len(days),
        "median_lead_min": len({i for _, i in leads}), "median_lead_full_min": len({i for _, i in full}),
    }
    for c in draws if len(days) >= MIN_DAYS else []:
        t = {n: sum(v * c[i] for i, v in sparse[n]) for n in names}
        for m, f in formulas.items():
            boot[m].append(f(t))
        boot["median_lead_min"].append(weighted_median(leads, c))
        boot["median_lead_full_min"].append(weighted_median(full, c))
    out = {"days": len(days), "windows": sum(d["windows"] for d in days),
           "truths": total["truths"], "found": total["found"], "detections": total["detections"],
           "false": total["false"], "episodes": total["episodes"],
           "false_episodes": total["false_episodes"], "radar_hours": total["hours"],
           "leads": len(leads), "leads_full": len(full)}

    def put(name, value, method="bootstrap", ci=None):
        if value is None:
            out[name] = {"value": None, "ci95": None, "ci_method": "undefined"}
            return
        if ci is None:
            enough = support[name] >= MIN_DAYS
            ci = interval(boot[name]) if enough else None
            method = method if ci else ("unstable" if enough else "too_few_days")
        out[name] = {"value": value, "ci95": ci, "ci_method": method}

    for m, f in formulas.items():
        value, ci, method = f(total), None, "bootstrap"
        if m.startswith("false") and total["hours"]:
            if value == 0:
                ci, method = [0.0, -math.log(0.025) / total["hours"]], "poisson_exact"
        elif value in (0, 1):
            n = {"pod": total["truths"], "far": total["detections"],
                 "csi": total["truths"] + total["false"]}[m]
            ci, method = wilson(round(value * n), n), "wilson"
        put(m, value, method, ci)
    ones = [1] * len(days)
    put("median_lead_min", weighted_median(leads, ones))
    put("median_lead_full_min", weighted_median(full, ones))
    if not tracked or (total["detections"] and not total["episodes"]):
        out["false_episodes_per_hour"] = {"value": None, "ci95": None, "ci_method": "no_tracks"}
    return out


# --- the report -----------------------------------------------------------------------------------

def strata(windows, detector, keep, storm_types, match_window):
    """{(kind, name): [per-day dict]} for one operating point over windows of one role and design."""
    types = {w["requested"]: storm_types.get(w["requested"], "unlabelled") for w in windows}
    keys = [("all", "all")] + [("distance", b) for _, _, b in BANDS] \
        + [("storm_type", t) for t in sorted(set(types.values()))]
    if any(t["range_km"] is None for w in windows for t in w["truths"].values()):
        keys.append(("distance", "unknown"))
    out = {k: {} for k in keys}

    def day(key, w):
        d = out[key].setdefault(w["day"], collections.Counter())
        if "leads" not in d:
            d["leads"], d["window"] = [], match_window
        return d

    for w in windows:
        counts, leads = count_window(w, detector, keep)
        for key in keys:
            if key[0] == "storm_type" and key[1] != types[w["requested"]]:
                continue
            band = key[1] if key[0] == "distance" else "all"
            d = day(key, w)
            d["hours"] += w["hours"]
            d["windows"] += 1
            for n, v in counts[band].items():
                d[n] += v
            d["leads"] += [(x, room) for b, x, room in leads if band in ("all", b)]
    return {k: [v[d] for d in sorted(v)] for k, v in out.items()}


def role_of(w, consulted, consulted_radar_days):
    if w["manifest"] in consulted or (w["requested"][:4], w["day"]) in consulted_radar_days:
        return "development"
    return "held_out"


def missing_truth(windows, storm_types):
    tornado = [w for w in windows if any(t["kind"] in TORNADO_KINDS for t in w["truths"].values())]
    surveys = [w for w in windows if any(t["kind"] == "tornado_survey" for t in w["truths"].values())]
    return {
        "windows_scored": len(windows),
        "no_tornado_truth": len(windows) - len(tornado),
        "no_hail_truth": sum(all(t["kind"] != "hail_report" for t in w["truths"].values()) for w in windows),
        "tornado_reports_but_no_survey": sum(w not in surveys for w in tornado),
        "survey_query_failed": sorted(w["requested"] for w in windows if w["survey_error"]),
        "tornado_reports_in_scan_gaps": sum(w["tornado_reports_unscanned"] for w in windows),
        "truths_without_range": sum(t["range_km"] is None for w in windows for t in w["truths"].values()),
        "no_dual_pol": sorted(w["requested"] for w in windows if not w["dual_pol_volumes"]),
        "no_sounding": sorted(w["requested"] for w in windows if w["sounding"] is None),
        "fewer_volumes_decoded_than_asked": sum(len(w["scanned"]) < w["asked"] for w in windows),
        "hrrr_hours": [sum((w["hrrr_hours"] or [0, 0])[i] for w in windows) for i in (0, 1)],
        "storm_type_unlabelled": sum(w["requested"] not in storm_types for w in windows),
    }


def build(exports, manifests, provenance, storm_types, replicates=REPLICATES):
    """The whole report. `exports` is {manifest: load_export(...)}, `manifests` {manifest: windows}
    for every manifest of the corpus, whether or not it was run."""
    configs = {json.dumps(e[0], sort_keys=True) for e in exports.values()}
    shared = {json.dumps({k: v for k, v in json.loads(c).items() if k != "volumes"}, sort_keys=True)
              for c in configs}
    if len(shared) > 1:
        raise ValueError(f"exports ran with different settings: {sorted(shared)}")
    config = json.loads(next(iter(shared))) if shared else {}
    by_design, coverage, overlaps = collections.defaultdict(list), {}, []
    for name in sorted(manifests):
        design = provenance["manifests"][name]["design"]
        row = {"design": design, "windows": len(manifests[name]), "run": name in exports,
               "scored": 0, "left_out": [], "not_run": len(manifests[name]), "missing": None}
        if name in exports:
            cfg, windows, left_out, not_run = exports[name]
            windows = [{**w, "manifest": name, "asked": cfg["volumes"],
                        "day": convective_day(parse_window(w["requested"])),
                        "hours": scanned_hours(w["scanned"])} for w in windows]
            by_design[design] += windows
            row.update(scored=len(windows), left_out=sorted(left_out), not_run=len(not_run),
                       volumes=cfg["volumes"], missing=missing_truth(windows, storm_types))
        coverage[name] = row
    for design in by_design:
        by_design[design], dropped = drop_overlaps(by_design[design])
        overlaps += [{"design": design, "dropped": a, "overlaps": b} for a, b in dropped]

    results, splits, cache = [], {}, {}
    for detector in sorted(provenance["detectors"]):
        consulted = consulted_manifests(provenance, detector)
        radar_days = {(k[:4], convective_day(parse_window(k))) for m in consulted for k in manifests[m]}
        dates = {d for _, d in radar_days}
        role = {id(w): role_of(w, consulted, radar_days) for ws in by_design.values() for w in ws}
        splits[detector] = {
            "consulted_manifests": sorted(consulted),
            "held_out_manifests": sorted(set(manifests) - consulted),
            "held_out_windows_scored": sum(r == "held_out" for r in role.values()),
            "moved_to_development_for_a_shared_radar_day": sorted(
                w["requested"] for ws in by_design.values() for w in ws
                if role[id(w)] == "development" and w["manifest"] not in consulted),
            "held_out_windows_sharing_a_date_with_development": sum(
                w["day"] in dates for ws in by_design.values() for w in ws if role[id(w)] == "held_out"),
        }
        for r in ("development", "held_out"):
            for design in sorted(by_design):
                chosen = [w for w in by_design[design] if role[id(w)] == r]
                windows = [w for w in chosen if usable(w, detector)]
                if not windows:
                    continue
                for point, kind, keep in POINTS:
                    if kind != detector:
                        continue
                    groups = strata(windows, kind, keep, storm_types, 15)
                    for (by, name), days in groups.items():
                        if not days:
                            continue
                        n = len(days)
                        if n not in cache:
                            cache[n] = resamples(n, f"hookecho-verification-1:{n}", replicates)
                        results.append({"point": point, "detector": kind, "role": r, "design": design,
                                        "by": by, "stratum": name,
                                        "windows_unusable": len(chosen) - len(windows),
                                        **stats(days, cache[n], kind in TRACKED)})
    return {
        "schema": 1,
        "config": config,
        "shipped_config": {k: config.get(k) for k in SHIPPED} == SHIPPED,
        "bootstrap": {"replicates": replicates, "cluster": "convective day (12Z-12Z)", "min_days": MIN_DAYS},
        "splits": splits,
        "coverage": coverage,
        "overlapping_windows_dropped": overlaps,
        "results": results,
    }


def rounded(x):
    if isinstance(x, float):
        return round(x, 6)
    if isinstance(x, dict):
        return {k: rounded(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [rounded(v) for v in x]
    return x


def to_json(report):
    return json.dumps(rounded(report), indent=1, sort_keys=True) + "\n"


MARK = {"wilson": "†", "poisson_exact": "†", "too_few_days": " (no CI)", "unstable": " (no CI)"}


def cell(m, digits=2):
    if m["value"] is None:
        return "—"
    out = f"{m['value']:.{digits}f}"
    if m["ci95"]:
        out += f" [{m['ci95'][0]:.{digits}f}, {m['ci95'][1]:.{digits}f}]"
    return out + MARK.get(m["ci_method"], "")


HEAD = ("| {first} | days / windows | hours | truths | detections | POD | FAR | CSI | false /h | "
        "false episodes /h | lead, min (n) | lead, full window (n) |\n|" + "---|" * 12)


def table_row(first, r):
    return (f"| {first} | {r['days']} / {r['windows']} | {r['radar_hours']:.1f} | {r['truths']} | "
            f"{r['detections']} | {cell(r['pod'])} | {cell(r['far'])} | {cell(r['csi'])} | "
            f"{cell(r['false_per_hour'])} | {cell(r['false_episodes_per_hour'])} | "
            f"{cell(r['median_lead_min'], 1)} ({r['leads']}) | "
            f"{cell(r['median_lead_full_min'], 1)} ({r['leads_full']}) |")


def to_markdown(report):
    out = ["<!-- Generated by scripts/verification/stratify.py; do not edit. -->", "",
           "# Stratified detector verification: tables", "",
           "95% intervals: bootstrap over convective days. † Wilson or exact Poisson, where every day "
           "agrees (too narrow: it ignores clustering). — undefined: no truths, detections, leads or "
           "tracks. (no CI): under five days hold "
           "any of what is measured. CSI is 0 wherever there are false alarms and no truths. "
           "Leads are medians over the truths that were found: a missed one has none, so read them with POD.", "",
           f"Run settings: `{json.dumps(report['config'], sort_keys=True)}`"
           + ("" if report["shipped_config"] else " **(not the shipped settings)**"), "",
           "## Coverage and missing truth", "",
           "| Manifest | Design | Windows | Scored | Left out | Not run | No tornado truth | Reports, no survey "
           "| Survey query failed | Reports in scan gaps | No dual-pol | No sounding | Short of volumes "
           "| HRRR hours | No storm type |", "|" + "---|" * 15]
    for name, c in report["coverage"].items():
        m = c["missing"]
        tail = "— | " * 9 + "—" if m is None else " | ".join(str(x) for x in (
            m["no_tornado_truth"], m["tornado_reports_but_no_survey"], len(m["survey_query_failed"]),
            m["tornado_reports_in_scan_gaps"], len(m["no_dual_pol"]), len(m["no_sounding"]),
            m["fewer_volumes_decoded_than_asked"], "/".join(map(str, m["hrrr_hours"])),
            m["storm_type_unlabelled"]))
        out.append(f"| {name} | {c['design']} | {c['windows']} | {c['scored']} | {len(c['left_out'])} | "
                   f"{c['not_run']} | {tail} |")
    out += ["", "## Development and held-out", "",
            "| Detector | Held-out manifests | Held-out windows scored | Moved to development (shared radar-day) "
            "| Held-out windows sharing a date with development |", "|---|---|---|---|---|"]
    for d, s in report["splits"].items():
        out.append(f"| {d} | {', '.join(s['held_out_manifests']) or '**none**'} | {s['held_out_windows_scored']} | "
                   f"{len(s['moved_to_development_for_a_shared_radar_day'])} | "
                   f"{s['held_out_windows_sharing_a_date_with_development']} |")
    for role, title in (("held_out", "Held-out events"), ("development", "Development events")):
        out += ["", f"## {title}"]
        rows = [r for r in report["results"] if r["role"] == role]
        absent = sorted(set(report["splits"]) - {r["detector"] for r in rows})
        if absent:
            out += ["", f"No {title.lower()} for: {', '.join(absent)}."]
        for design in sorted({r["design"] for r in rows}):
            mine = [r for r in rows if r["design"] == design]
            out += ["", f"### {title}: {design}", "", HEAD.format(first="Operating point")]
            out += [table_row(r["point"], r) for r in mine if r["by"] == "all"]
            for by, label in (("distance", "Distance"), ("storm_type", "Storm type")):
                if by == "storm_type" and {r["stratum"] for r in mine if r["by"] == by} == {"unlabelled"}:
                    out += ["", "By storm type: every window here is unlabelled."]
                    continue
                out += ["", HEAD.format(first=f"Operating point, {label.lower()}")]
                out += [table_row(f"{r['point']}, {r['stratum']}", r) for r in mine if r["by"] == by]
    return "\n".join(out) + "\n"


def corpus_manifests(provenance, docs=os.path.join(REPO, "docs")):
    on_disk = {m.group(1) for f in os.listdir(docs) if (m := re.fullmatch(r"backtest-(.+)\.txt", f))}
    if on_disk != set(provenance["manifests"]):
        raise ValueError("provenance.json and docs/backtest-*.txt differ: "
                         f"{sorted(on_disk ^ set(provenance['manifests']))}")
    return {m: read_manifest(os.path.join(docs, f"backtest-{m}.txt")) for m in sorted(on_disk)}


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("exports", nargs="+", help="export directories, each named after its manifest")
    p.add_argument("--json")
    p.add_argument("--markdown")
    args = p.parse_args()
    with open(os.path.join(HERE, "provenance.json"), encoding="utf-8") as f:
        provenance = json.load(f)
    manifests = corpus_manifests(provenance)
    exports = {}
    for d in args.exports:
        name = os.path.basename(os.path.normpath(d))
        if name not in manifests:
            sys.exit(f"{d}: no manifest docs/backtest-{name}.txt")
        if name in exports:
            sys.exit(f"{d}: {name} given twice")
        exports[name] = load_export(d, manifests[name])
    report = build(exports, manifests, provenance, load_storm_types(os.path.join(HERE, "storm_types.csv")))
    for path, text in ((args.json, to_json(report)), (args.markdown, to_markdown(report))):
        if path:
            with open(path, "w", encoding="utf-8", newline="\n") as f:
                f.write(text)
    if not (args.json or args.markdown):
        print(to_markdown(report), end="")


if __name__ == "__main__":
    main()

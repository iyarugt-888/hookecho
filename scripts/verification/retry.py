#!/usr/bin/env python3
"""Rerun only the windows whose inputs failed to download, and put them back into their exports.

  python3 scripts/verification/retry.py pick EXPORTS RETRY
  MANIFESTS=RETRY/manifests scripts/verification/run.sh RETRY/exports JOBS $(cat RETRY/names)
  python3 scripts/verification/retry.py splice EXPORTS RETRY

`pick` takes windows left out by an error, and scored ones with an undecoded volume, no sounding, or
an HRRR hour missing since that archive began. An archive that simply holds no volumes is not
retried. `splice` accepts a rerun only where no input got worse and one got better, whatever the
detectors then say, and lists the accepted windows under "retried" in windows.json. It removes that
export's summary.json, which describes the first run only.
"""
import csv
import json
import os
import sys

HRRR_ARCHIVE_FROM = "2014-08-01"


def damaged(w):
    if w["left_out"] is not None:
        return "error" in w["left_out"]
    have, want = w["hrrr_hours"]
    return (len(w["scanned"]) < w["volumes_listed"] or w["sounding"] is None
            or (have < want and w["requested"][5:15] >= HRRR_ARCHIVE_FROM))


def label_groups(windows):
    """Windows by export label: lines that start at one volume share their candidate rows, so they
    are rerun and replaced together. A left-out window has no rows and stands alone."""
    groups = {}
    for w in windows:
        key = ("left out", w["requested"]) if w["left_out"] is not None else ("scored", w["label"])
        groups.setdefault(key, []).append(w)
    return list(groups.values())


def completeness(w):
    if w["left_out"] is not None:
        return (0, 0, 0, 0, 0)
    return (1, len(w["scanned"]), int(w["sounding"] is not None), w["hrrr_hours"][0],
            int(w["survey_error"] is None))


def splice(old, old_rows, new, new_rows):
    """(windows doc, rows) with the accepted reruns in place."""
    if old["config"] != new["config"] or old["schema"] != new["schema"]:
        raise ValueError("the rerun used other settings than the export")
    fresh = {w["requested"]: w for w in new["windows"]}
    accepted, gone, came = {}, set(), set()
    for group in label_groups(old["windows"]):
        again = [fresh.get(w["requested"]) for w in group]
        if None in again:
            continue
        pairs = [(completeness(a), completeness(b)) for a, b in zip(group, again)]
        if (all(y >= x for a, b in pairs for x, y in zip(a, b)) and any(a != b for a, b in pairs)):
            accepted |= {w["requested"]: w for w in again}
            gone |= {w["label"] for w in group if w["left_out"] is None}
            came |= {w["label"] for w in again if w["left_out"] is None}
    windows = [accepted.get(w["requested"], w) for w in old["windows"]]
    # A rerun can recover an earlier first volume and so take a label another window already has.
    held = {w["label"] for w in windows if w["left_out"] is None and w["requested"] not in accepted}
    rows = [r for r in old_rows if r["event"] not in gone or r["event"] in held]
    rows += [r for r in new_rows if r["event"] in came - held]
    retried = sorted(set(old.get("retried", [])) | set(accepted))
    return {**old, "windows": windows, "retried": retried}, rows


def read(directory):
    with open(os.path.join(directory, "windows.json"), encoding="utf-8") as f:
        doc = json.load(f)
    with open(os.path.join(directory, "candidates.csv"), encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f)
        return doc, list(reader), reader.fieldnames


def pick(exports, retry):
    os.makedirs(os.path.join(retry, "manifests"), exist_ok=True)
    names = []
    for name in sorted(os.listdir(exports)):
        path = os.path.join(exports, name, "windows.json")
        if not os.path.exists(path):
            continue
        with open(path, encoding="utf-8") as f:
            windows = json.load(f)["windows"]
        lines = [w["requested"] for g in label_groups(windows) if any(map(damaged, g)) for w in g]
        if lines:
            names.append(name)
            with open(os.path.join(retry, "manifests", f"backtest-{name}.txt"), "w") as f:
                f.write("\n".join(lines) + "\n")
            print(f"{name}: {len(lines)} of {len(windows)} windows to rerun")
    with open(os.path.join(retry, "names"), "w") as f:
        f.write("\n".join(names) + "\n")


def splice_all(exports, retry):
    for name in sorted(os.listdir(os.path.join(retry, "exports"))):
        if not os.path.exists(os.path.join(retry, "exports", name, "windows.json")):
            continue
        target = os.path.join(exports, name)
        old, old_rows, fields = read(target)
        new, new_rows, new_fields = read(os.path.join(retry, "exports", name))
        if fields != new_fields:
            raise ValueError(f"{name}: the rerun's candidates.csv has other columns")
        doc, rows = splice(old, old_rows, new, new_rows)
        with open(os.path.join(target, "candidates.csv.new"), "w", encoding="utf-8", newline="") as f:
            out = csv.DictWriter(f, fields, lineterminator="\n")
            out.writeheader()
            out.writerows(rows)
        with open(os.path.join(target, "windows.json.new"), "w", encoding="utf-8") as f:
            json.dump(doc, f, indent=1)
        for part in ("candidates.csv", "windows.json"):
            os.replace(os.path.join(target, part + ".new"), os.path.join(target, part))
        if os.path.exists(os.path.join(target, "summary.json")):
            os.remove(os.path.join(target, "summary.json"))
        took = len(set(doc["retried"]) - set(old.get("retried", [])))
        print(f"{name}: {took} of {len(new['windows'])} reruns accepted")


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in ("pick", "splice"):
        sys.exit(__doc__)
    (pick if sys.argv[1] == "pick" else splice_all)(sys.argv[2], sys.argv[3])

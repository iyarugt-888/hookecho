"""Check Moore replay consistency independently from playback speed."""

import argparse
import json
import math
from pathlib import Path

REQUIRED = {"strict.json": "strict 4 fps", "linked-radars.json": "strict linked"}
COUNTS = ("passes", "map_scan_changes", "grid_scans_painted", "passes_3d_blank",
          "passes_mixed_scans", "passes_section_behind_map")


def evaluate(run, minimum=0.0):
    for key in COUNTS:
        if type(run[key]) is not int or not 0 <= run[key] <= run["passes"]:
            raise ValueError(f"Invalid {key}")
    duration = run["seconds"]
    p95 = run["pass_ms"]["p95"]
    if any(type(v) not in (float, int) or not math.isfinite(v) or v <= 0
           for v in (duration, p95)):
        raise ValueError("Invalid time measurement")
    speed = run["map_scan_changes"] / duration
    issues = [k for k in COUNTS[3:] if run[k]]
    if run["map_scan_changes"] != run["grid_scans_painted"]:
        issues.append("map and volume counts differ")
    if duration < 15 or run["map_scan_changes"] < 2:
        issues.append("insufficient replay")
    if speed < minimum:
        issues.append("below scan rate target")
    return speed, issues


def check(directory, minimum, smooth):
    required = REQUIRED.copy()
    if smooth:
        required["strict-smooth.json"] = "strict with smooth map volume"
    failed = False
    for file, label in required.items():
        doc = json.loads((directory / file).read_text())
        matches = [r for r in doc["runs"] if r["label"] == label]
        if len(matches) != 1:
            raise ValueError(f"Expected exactly one {label} result in {file}")
        run = matches[0]
        speed, issues = evaluate(run, minimum)
        failed |= bool(issues)
        print(f"{label} · {doc['adapter']} · {doc['profile']} · "
              f"{run['passes']} passes · {speed:.3f} scan changes/s · "
              f"p95 {run['pass_ms']['p95']:.1f} ms · "
              f"{', '.join(issues) if issues else 'consistent'}")
    return int(failed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--smooth", action="store_true")
    parser.add_argument("--min-scans-per-second", type=float, default=0.0)
    args = parser.parse_args()
    if not math.isfinite(args.min_scans_per_second) or args.min_scans_per_second < 0:
        parser.error("Choose a finite, nonnegative rate")
    raise SystemExit(check(args.directory, args.min_scans_per_second, args.smooth))

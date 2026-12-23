"""Validate HookEcho competitive evidence. No estimate counts as a certification."""

import argparse
import json
import math
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DIMENSIONS = ("functionality", "correctness", "performance", "usability", "verification")
WEIGHTS = (25, 25, 20, 20, 10)
SCIENCE = (15, 40, 10, 10, 25)
CATEGORIES = (
    "desktop android wear web auto radar-science live-radar storm-analysis volume archive "
    "forecast models interface accessibility reliability engineering documentation distribution value "
    "location alerts playback satellite international gis broadcast automation privacy battery"
).split()
DEVICE = {"desktop", "android", "wear", "auto", "web", "battery", "alerts", "accessibility"}


def assess(name, entry, root=ROOT):
    scores = entry.get("scores", {})
    if not scores:
        return None, "unverified"
    if set(scores) != set(DIMENSIONS):
        raise ValueError(f"{name} needs all five dimensions")
    numbers = [scores[d] for d in DIMENSIONS]
    if any(type(v) not in (int, float) or not math.isfinite(v) or not 0 <= v <= 10 for v in numbers):
        raise ValueError(f"{name} needs finite scores between zero and ten")
    evidence = entry.get("evidence", [])
    if not evidence or not entry.get("revision") or not entry.get("reviewer"):
        return None, "missing evidence, revision or reviewer"
    for path in evidence:
        file = (root / path).resolve()
        if not file.is_relative_to(root.resolve()) or not file.is_file() or not file.stat().st_size:
            raise ValueError(f"Missing or invalid repository evidence {path}")
    if entry.get("critical_open") is not False:
        return None, "critical issues open or unreviewed"
    if name in DEVICE and entry.get("physical_verified") is not True:
        return None, "physical validation outstanding"
    scientific = name in {"radar-science", "storm-analysis"}
    if scientific and entry.get("independent_validation") is not True:
        return None, "independent validation outstanding"
    weights = SCIENCE if scientific else WEIGHTS
    score = math.fsum(v * w for v, w in zip(numbers, weights)) / 100
    target = {"archive": 9.5, "value": 10.0}.get(name, 9.2)
    return score, "pass" if score >= target else "below target"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--require-pass", action="store_true")
    parser.add_argument("--file", type=Path, default=ROOT / "roadmaps/competitive/evidence.json")
    args = parser.parse_args()
    entries = json.loads(args.file.read_text())
    if set(entries) != set(CATEGORIES):
        raise ValueError("Category list changed or incomplete")
    passed = 0
    for name in CATEGORIES:
        score, status = assess(name, entries[name])
        passed += status == "pass"
        print(f"{name:<20} {score if score is not None else '—'}  {status}")
    print(f"{passed}/{len(CATEGORIES)} categories certified")
    return int(args.require_pass and passed != len(CATEGORIES))


if __name__ == "__main__":
    raise SystemExit(main())

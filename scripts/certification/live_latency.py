#!/usr/bin/env python3
"""Pool live observation files into p50/p95/p99 per provider and stage.

Each file is one run of `observe_live_revisions`: a {"run": ...} line, then one revision per
line, then a {"deliveries": ...} count of what became of every update. A percentile the sample cannot support, and a stage nobody measured, prints as null.
Cross-clock stages contain the unknown offset between the source's clock and the observer's.
"""
import argparse
import json
import math
import pathlib
import sys

MONOTONIC = "client monotonic"
CLIENT_UTC = "client UTC, both ends"
CROSS = "source UTC to client UTC, offset unknown"


def last_radial(row):
    raw = row["identity"]["raw_acquisition"] or {}
    if raw.get("unknown_clock_radials"):
        return None  # an unknown clock may be the last one
    known = raw.get("known_interval_unix_ms")
    return known[1] if known else None


def between(end, start):
    return None if end is None or start is None else float(end - start)


def micros(name):
    return lambda row: None if row.get(name) is None else row[name] / 1000


STAGES = {
    "last_radial_to_published": ("source UTC, two source clocks",
                                 lambda r: between(r["published_unix_ms"], last_radial(r))),
    "published_to_first_byte": (CROSS,
                                lambda r: between(r["first_byte_unix_ms"], r["published_unix_ms"])),
    "last_radial_to_first_byte": (CROSS,
                                  lambda r: between(r["first_byte_unix_ms"], last_radial(r))),
    "first_byte_to_complete": (CLIENT_UTC, micros("first_byte_to_complete_us")),
    "decode_work": (MONOTONIC, micros("decode_work_us")),
    "receipt_to_accept": (MONOTONIC, micros("receipt_to_accept_us")),
    "receipt_to_gpu_callback": (MONOTONIC, micros("receipt_to_gpu_callback_us")),
    "receipt_to_present_returned": (MONOTONIC, micros("receipt_to_present_returned_us")),
    "last_radial_to_accept": (CROSS, lambda r: between(r["accepted_unix_ms"], last_radial(r))),
    "receipt_to_visible_presentation": (MONOTONIC, micros("receipt_to_visible_presentation_us")),
}


def percentile(values, percent):
    """Nearest rank; None until at least one sample can lie above it."""
    if len(values) < math.ceil(100 / (100 - percent)):
        return None
    return sorted(values)[max(1, math.ceil(len(values) * percent / 100)) - 1]


def load(path):
    lines = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    if not lines or "run" not in lines[0]:
        raise ValueError(f"{path}: no run header")
    header, rows = dict(lines[0]["run"]), [line for line in lines[1:] if "identity" in line]
    for line in lines[1:]:
        header.update({key: line[key] for key in ("deliveries",) if key in line})
    return header, rows


def pool(runs, target=1000):
    """`runs` is a list of (header, rows). The same revision observed twice counts once."""
    seen, providers = set(), {}
    duplicates = 0
    for header, rows in runs:
        for row in rows:
            identity = row["identity"]
            key = (identity["site"], identity["provider"], identity["volume"])
            if key in seen:
                duplicates += 1
                continue
            seen.add(key)
            providers.setdefault(identity["provider"] or "unknown", []).append(row)
    stages = []
    for provider, rows in sorted(providers.items()):
        for name, (clock, read) in STAGES.items():
            values = [value for value in map(read, rows) if value is not None]
            stages.append({
                "provider": provider, "stage": name, "clock": clock,
                "samples": len(values), "not_measured": len(rows) - len(values),
                "negative_samples": sum(value < 0 for value in values),
                "p50_ms": percentile(values, 50), "p95_ms": percentile(values, 95),
                "p99_ms": percentile(values, 99), "max_ms": max(values, default=None),
            })
    deliveries = {}
    for header, _ in runs:
        for name, count in header.get("deliveries", {}).items():
            deliveries[name] = deliveries.get(name, 0) + count
    return {
        "deliveries": deliveries or None,
        "observations": len(seen), "target": target, "target_met": len(seen) >= target,
        "repeated_observations_dropped": duplicates,
        "sites": sorted({header["site"] for header, _ in runs}),
        "runs": [dict(header, observations=len(rows)) for header, rows in runs],
        "stages": stages,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=pathlib.Path)
    parser.add_argument("--target", type=int, default=1000)
    parser.add_argument("--out", type=pathlib.Path)
    args = parser.parse_args(argv)
    report = pool([load(path) for path in args.files], args.target)
    if args.out:
        args.out.write_text(json.dumps(report, indent=1) + "\n")
    show = lambda v: "null" if v is None else f"{v:.0f}" if abs(v) >= 100 else f"{v:.1f}"
    print(f"{report['observations']} of {args.target} observations, {len(report['sites'])} sites")
    for s in report["stages"]:
        print(f"{s['provider']} | {s['stage']} | n={s['samples']} | "
              f"{show(s['p50_ms'])} | {show(s['p95_ms'])} | {show(s['p99_ms'])} | {s['clock']}")
    return 0 if report["target_met"] else 3


if __name__ == "__main__":
    sys.exit(main())

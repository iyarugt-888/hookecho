#!/usr/bin/env python3
"""Sum up what `app_frames_reach_an_x11_screen` wrote: receipt to pixels read off the screen.

Each file is one run: a {"run": ...} line, then one row for each accepted revision. A revision with
no frame seen is counted as missing under its reason; no other stage ever stands in for it. The
screen was looked at from time to time, so each time is the first look that found the frame. The
look before it, `visible_not_before_us`, bounds it from below.
"""
import argparse
import collections
import gzip
import json
import pathlib
import sys

from live_latency import percentile

# Nothing here has been watched on these. They are listed so that a gap reads as one.
UNMEASURED = ["Linux, Wayland", "Linux, a real GPU and monitor", "Windows", "macOS", "Android", "browser"]
# Phases in which the window was not, or hardly, on the screen.
AWAY = {"minimized", "covered but for an edge", "covered whole"}


def load(path):
    text = gzip.decompress(path.read_bytes()).decode() if path.suffix == ".gz" else path.read_text()
    lines = [json.loads(line) for line in text.splitlines()]
    return lines[0]["run"], lines[1:]


def ms(row, name):
    value = row.get(name)
    return None if value is None else value / 1000


def table(rows):
    seen = sorted(v for v in (ms(r, "receipt_to_visible_presentation_us") for r in rows) if v is not None)
    gpu = sorted(v for v in (ms(r, "receipt_to_gpu_callback_us") for r in rows) if v is not None)
    looks = [ms(r, "receipt_to_visible_presentation_us") - ms(r, "visible_not_before_us")
             for r in rows if ms(r, "receipt_to_visible_presentation_us") is not None]
    missing = collections.Counter(r["presentation_unavailable_reason"] for r in rows
                                  if r.get("receipt_to_visible_presentation_us") is None)
    return {
        "revisions": len(rows), "seen": len(seen), "missing": dict(missing),
        "p50_ms": percentile(seen, 50), "p95_ms": percentile(seen, 95), "p99_ms": percentile(seen, 99),
        "max_ms": max(seen, default=None), "longest_gap_between_looks_ms": max(looks, default=None),
        "gpu_done": len(gpu), "gpu_p50_ms": percentile(gpu, 50),
        "surface_generations": sorted({r["surface_generation"] for r in rows if r.get("surface_generation")}),
    }


def summarize(runs):
    phases = collections.OrderedDict()
    for _, rows in runs:
        for row in rows:
            phases.setdefault(row["phase"], []).append(row)
    on_screen = [r for name, rows in phases.items() if name not in AWAY for r in rows]
    away = [r for name, rows in phases.items() if name in AWAY for r in rows]
    platform = "Linux, X11 (software server and software Vulkan)"
    return {
        "runs": [header for header, _ in runs],
        "platforms": {platform: table(on_screen), **{p: "not measured" for p in UNMEASURED}},
        "window_away": table(away),
        "panes": {str(p): table([r for r in on_screen if r["identity"]["receiver_pane"] == p])
                  for p in sorted({r["identity"]["receiver_pane"] for r in on_screen})},
        "phases": {name: table(rows) for name, rows in phases.items()},
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=pathlib.Path)
    parser.add_argument("--out", type=pathlib.Path)
    args = parser.parse_args(argv)
    report = summarize([load(path) for path in args.files])
    if args.out:
        args.out.write_text(json.dumps(report, indent=1) + "\n")
    show = lambda v: "null" if v is None else f"{v:.0f}"
    for group in ("platforms", "panes", "phases"):
        for name, t in report[group].items():
            if isinstance(t, str):
                print(f"{name} | {t}")
                continue
            print(f"{name} | {t['seen']} of {t['revisions']} | {show(t['p50_ms'])} | {show(t['p95_ms'])} | "
                  f"{show(t['p99_ms'])} | {show(t['max_ms'])} | GPU {t['gpu_done']}, {show(t['gpu_p50_ms'])} | {t['missing']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

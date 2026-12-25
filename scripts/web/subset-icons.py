#!/usr/bin/env python3
"""Rebuild crates/hookecho/data/fonts/Phosphor-subset.ttf: the icons the app names, no others.

The browser build carries this instead of the whole 1,500-icon face. `cargo test icon_subset`
fails when the source names an icon the subset lacks; run this then.

Usage: python3 scripts/web/subset-icons.py    (needs: pip install fonttools)
"""
import json
import pathlib
import re
import subprocess

from fontTools import subset

ROOT = pathlib.Path(__file__).resolve().parents[2]
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT))
crate = pathlib.Path(next(p["manifest_path"] for p in meta["packages"]
                          if p["name"] == "egui-phosphor")).parent
icons = dict(re.findall(r'pub const ([A-Z0-9_]+): &str = "\\u\{([0-9A-Fa-f]+)\}";',
                        (crate / "src/variants/regular.rs").read_text()))
used = set()
for path in (ROOT / "crates/hookecho/src").rglob("*.rs"):
    text = path.read_text()
    if "egui_phosphor" in text:
        used |= icons.keys() & set(re.findall(r"\b[A-Z][A-Z0-9_]*\b", text))

out = ROOT / "crates/hookecho/data/fonts/Phosphor-subset.ttf"
options = subset.Options(layout_features=[], notdef_outline=True)
options.recalc_timestamp = False
font = subset.load_font(str(crate / "res/Phosphor.ttf"), options)
subsetter = subset.Subsetter(options)
subsetter.populate(unicodes=[int(icons[name], 16) for name in used])
subsetter.subset(font)
subset.save_font(font, str(out), options)
print(f"{len(used)} icons, {out.stat().st_size} bytes")

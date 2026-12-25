#!/usr/bin/env python3
"""Divide the browser wasm into what the app needs to start and the rest, with Binaryen's wasm-split.

    split.py <named.wasm> <first.wasm> <rest.wasm>     what build.sh runs
    split.py --record <named.wasm> <profile>...        add to start-functions.txt

The first file holds every function that start-functions.txt names, and every function that ESSENTIAL
matches, used in that recording or not: drawing, radar decoding, the live feed, warnings, errors and
the app's own loading and polling.
All others go to the second, which web/wasm-rest.js loads straight after the start. A function the
list does not know yet, such as a new one, only ever costs a visitor an early load of the second
file, so the list need not be redone with every change. scripts/web/shell-check.mjs makes the
profiles; see docs/certification/web-payload.
"""
import os
import re
import subprocess
import sys
import tempfile

LIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "start-functions.txt")
# By the crate a function is of, and by anything its name mentions, type arguments included.
ESSENTIAL = re.compile(
    r"^[<&(\[ ]*(?:mut |dyn )?(?:egui|eframe|epaint|emath|ecolor|egui_wgpu|wgpu\w*|naga|skrifa|harfrust|vello\w*"
    r"|std|console_\w+|wasm_bindgen\w*|js_sys|web_sys|reqwest|url|http|anyhow|chrono|thiserror|futures_\w+|nexrad_\w+|libbz2\w*|bzip2\w*|postcard)::"
    r"|^(?:core|alloc)::[^<]*$|^<(?:core|alloc)::[^<]*$|^core::ptr::drop_in_place|::drop_slow$|(?:Error|Result)\b[^<]*(?:Display|Debug|Error)>::"
    r"|^<hookecho::app::HookEchoApp>::(?:locate|spawn|poll|sync|start|apply|load|tick|request|fetch|refresh|update)[^<]*$"
    r"|alert|warn|level2|\blive|radar_feed|nexrad_|panic|hookecho::(?:geo|ui::firstrun)::|wxdata::sites::|SiteEntry|\bwgpu|\begui_wgpu")
PREFIX = "%"  # of the exports wasm-split adds; web/wasm-rest.js looks for it


def leb(b, i):
    r = s = 0
    while True:
        c = b[i]
        i += 1
        r |= (c & 127) << s
        s += 7
        if c < 128:
            return r, i


def text(b, i):
    n, i = leb(b, i)
    return b[i:i + n].decode(), i + n


def sections(b):
    if b[:8] != b"\0asm\1\0\0\0":
        sys.exit("split.py: not a wasm module")
    i = 8
    while i < len(b):
        size, at = leb(b, i + 1)
        yield b[i], at, at + size
        i = at + size


def function_names(b):
    """Every name in the module's name section."""
    for kind, i, _ in sections(b):
        if kind != 0:
            continue
        name, i = text(b, i)
        if name != "name":
            continue
        sub, i = b[i], i + 1
        size, i = leb(b, i)
        if sub == 0:  # the module's own name comes first when there is one
            i += size
            sub, i = b[i], i + 1
            size, i = leb(b, i)
        if sub == 1:
            count, i = leb(b, i)
            names = []
            for _ in range(count):
                _, i = leb(b, i)
                one, i = text(b, i)
                names.append(one)
            return names
    sys.exit("split.py: the module has no function names; [profile.web] must not strip them")


def table_exports(b):
    for kind, i, _ in sections(b):
        if kind == 7:
            count, i = leb(b, i)
            out = []
            for _ in range(count):
                name, i = text(b, i)
                what, i = b[i], i + 1
                _, i = leb(b, i)
                if what == 1:
                    out.append(name)
            return out
    return []


def plain_imports(b):
    """The module with its "exact" function imports made ordinary ones.

    Binaryen 130 marks every function the second file imports as exact (kind 0x20), whatever features
    it is given. Browsers do not take that yet, and for functions of a fixed type it says nothing more.
    """
    out = bytearray(b)
    for kind, i, _ in sections(b):
        if kind != 2:
            continue
        count, i = leb(b, i)
        for _ in range(count):
            _, i = text(b, i)
            _, i = text(b, i)
            what, i = b[i], i + 1
            if what in (0x00, 0x20):
                out[i - 1] = 0
                _, i = leb(b, i)
                continue
            i += {1: 1, 2: 0, 3: 1}[what]  # a table's or global's type: one byte, no type indices here
            if what == 3:
                i += 1
                continue
            limits, i = b[i], i + 1
            _, i = leb(b, i)
            if limits & 1:
                _, i = leb(b, i)
    return bytes(out)


def unescape(name):
    return re.sub(r"\\([0-9a-f]{2})", lambda m: chr(int(m[1], 16)), name)


def escape(name):
    """As wasm-split wants names in a file."""
    return re.sub(r"[^0-9A-Za-z!#$%&'*+\-./:<=>?@\\^_`|~]",
                  lambda m: "".join("\\%02x" % c for c in m[0].encode()), name)


def plain(name):
    """Without the crate hashes, which change with every compiler and dependency update."""
    return re.sub(r"\[[0-9a-f]{12,16}\]", "", unescape(name))


def short(name):
    """Without type arguments as well: every instance of a listed generic function counts as listed."""
    out, stack, depth = "", [], 0
    for i, c in enumerate(name):
        if c == "<":
            whole = depth == 0 and (i == 0 or name[i - 1] in "< &(")  # `<T>::f`, `<T as Trait>::f`
            stack.append(whole)
            if whole:
                out += c
            else:
                depth += 1
        elif c == ">" and name[i - 1] != "-" and stack:
            if not stack.pop():
                depth -= 1
            elif depth == 0:
                out += c
        elif depth == 0:
            out += c
    return re.sub(r"(::)+$", "", out)


def listed():
    with open(LIST, encoding="utf-8") as f:
        return {line.rstrip("\n") for line in f if line.strip() and not line.startswith("#")}


def split(named, first, rest):
    with open(named, "rb") as f:
        names = function_names(f.read())
    wanted = listed()
    known = {n: short(plain(n)) for n in names}
    found = wanted & set(known.values())
    if len(found) < 0.8 * len(wanted):
        print(f"split.py: only {len(found)} of the {len(wanted)} functions in start-functions.txt exist; "
              "the first file may miss some. Record it again.", file=sys.stderr)
    keep = [n for n in names if known[n] in wanted or ESSENTIAL.search(plain(n))]
    with tempfile.NamedTemporaryFile("w", suffix=".txt", encoding="utf-8") as f:
        f.write("\n".join(map(escape, map(unescape, keep))))
        f.flush()
        done = subprocess.run(["wasm-split", "--split", "-all", named, "--keep-funcs", "@" + f.name, "-o1", first,
                               "-o2", rest, "--export-prefix", PREFIX, "--placeholdermap"], capture_output=True, text=True)
    lost = done.stderr.count("does not exist")
    if done.returncode or lost:
        sys.exit(f"split.py: wasm-split failed ({lost} names not found): {done.stderr[-600:]}")
    with open(rest, "rb") as f:
        fixed = plain_imports(f.read())
    with open(rest, "wb") as f:
        f.write(fixed)
    with open(first, "rb") as f:
        tables = [t for t in table_exports(f.read()) if t.startswith(PREFIX)]
    # The page takes the last one for the table of stand-ins.
    if len(tables) != 2:
        sys.exit(f"split.py: expected two shared tables, found {tables}")
    # Which function each number stands for, to look up one that shell-check.mjs reports.
    os.replace(first + ".placeholders", os.path.join("target", "wasm-stand-ins.txt"))
    print(f"split: {len(keep)} of {len(names)} functions in the first file")


def record(named, profiles):
    with tempfile.TemporaryDirectory() as tmp:
        merged = os.path.join(tmp, "all.prof")
        subprocess.run(["wasm-split", "--merge-profiles", *profiles, "-o", merged], check=True)
        shown = subprocess.run(["wasm-split", "--print-profile", merged, named], check=True, capture_output=True,
                               text=True).stdout
    used = {plain(line[2:]) for line in shown.splitlines() if line.startswith("+ ")}
    # Added to: what a run calls depends on the weather. Names the app no longer has go.
    with open(named, "rb") as f:
        exist = {short(plain(n)) for n in function_names(f.read()) if not ESSENTIAL.search(plain(n))}
    lines = sorted({short(n) for n in used if not ESSENTIAL.search(n)} | (listed() & exist))
    with open(LIST, "w", encoding="utf-8") as f:
        f.write("# Functions the browser build called from the start through live radar, warnings, playback and an\n"
                "# offline file. Written by `split.py --record`; those ESSENTIAL matches there are left out.\n")
        f.write("\n".join(lines) + "\n")
    print(f"{len(used)} functions called, {len(lines)} names listed")


if __name__ == "__main__":
    if len(sys.argv) > 3 and sys.argv[1] == "--record":
        record(sys.argv[2], sys.argv[3:])
    elif len(sys.argv) == 4:
        split(*sys.argv[1:])
    else:
        sys.exit(__doc__)

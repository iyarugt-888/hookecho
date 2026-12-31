#!/usr/bin/env python3
"""Check a set of WSV3 build files and write the build.json the installed apps update from.

The publish job of .github/workflows/wsv3-redesign-build.yml runs this before it touches a
release. It publishes nothing itself, so it also runs locally, on a downloaded build:

    python3 scripts/release/rolling_build.py check DIR --build N --sha COMMIT

checks files already published (DIR holds build.json too), and `write` instead of `check`
creates build.json. Any missing, extra, truncated or mismatched file is an error, and `write`
leaves no build.json behind when one is found.

The APKs carry the commit they were built from, and the phone the hash of its watch APK, so those
are read back out of the files. The Windows files carry no commit: they are tied to it only by
coming from the same workflow run.
"""

import argparse
import datetime
import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path

PHONE = "HookEcho-wsv3-arm64-v8a.apk"
WATCH = "HookEcho-wsv3-wearos.apk"
WINDOWS = ("HookEcho-setup-x86_64.exe", "HookEcho-portable-x86_64.exe")
ASSETS = (*WINDOWS, PHONE, WATCH)
LIBRARIES = {
    PHONE: ("lib/arm64-v8a/libhookecho.so", "lib/arm64-v8a/libhookecho_lite.so"),
    WATCH: ("lib/arm64-v8a/libhookecho_lite.so", "lib/armeabi-v7a/libhookecho_lite.so"),
}


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def apk_problems(path, build, sha, watch_hash):
    try:
        with zipfile.ZipFile(path) as apk:
            damaged = apk.testzip()
            if damaged:
                return [f"{path.name}: {damaged} is corrupt"]
            names = set(apk.namelist())
            problems = [
                f"{path.name}: no {lib}" for lib in LIBRARIES[path.name] if lib not in names
            ]
            if "AndroidManifest.xml" not in names:
                return problems + [f"{path.name}: no AndroidManifest.xml"]
            if path.name == WATCH:
                # Binary XML: strings are UTF-16 or UTF-8, each followed by a NUL.
                manifest = apk.read("AndroidManifest.xml")
                wanted = {f"build-{build}": "build", f"sha-{sha}": "commit"}
                for text, what in wanted.items():
                    if not any(
                        (text + "\0").encode(enc) in manifest for enc in ("utf-16le", "utf-8")
                    ):
                        problems.append(f"{path.name}: not from {what} {text}")
            else:
                dex = [apk.read(n) for n in names if re.fullmatch(r"classes\d*\.dex", n)]
                for text, what in ((sha, "commit"), (watch_hash, "this watch APK, sha256")):
                    if not any(text.encode() in d for d in dex):
                        problems.append(f"{path.name}: not built from {what} {text}")
            return problems
    except (zipfile.BadZipFile, OSError) as e:
        return [f"{path.name}: not a readable APK ({e})"]


def problems(folder, build, sha):
    """Everything wrong with the build files in `folder`, as sentences. Empty means publishable."""
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        return [f"{sha!r} is not a full commit id"]
    if build <= 0:
        return [f"{build} is not a build number"]
    folder = Path(folder)
    found = {p.name for p in folder.iterdir()} - {"build.json"} if folder.is_dir() else set()
    out = [f"{name}: missing" for name in ASSETS if name not in found]
    out += [f"{name}: not a file of this build" for name in sorted(found - set(ASSETS))]
    for name in WINDOWS:
        if name in found:
            with open(folder / name, "rb") as f:
                if f.read(2) != b"MZ":
                    out.append(f"{name}: not a Windows executable")
    watch_hash = sha256(folder / WATCH) if WATCH in found else "(missing)"
    for name in (PHONE, WATCH):
        if name in found:
            out += apk_problems(folder / name, build, sha, watch_hash)
    return out


def record_problems(folder, build, sha):
    """What a published build.json says that the files beside it do not."""
    try:
        record = json.loads((Path(folder) / "build.json").read_text())
    except (OSError, ValueError) as e:
        return [f"build.json: {e}"]
    out = [
        f"build.json: {key} is {record.get(key)!r}, not {want!r}"
        for key, want in (("build", build), ("sha", sha))
        if record.get(key) != want
    ]
    hashes = {n: sha256(Path(folder) / n) for n in ASSETS if (Path(folder) / n).is_file()}
    if record.get("assets") != hashes:
        out.append("build.json: its files and hashes are not the ones here")
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("mode", choices=("write", "check"))
    ap.add_argument("folder", type=Path)
    ap.add_argument("--build", type=int, required=True)
    ap.add_argument("--sha", required=True)
    ap.add_argument("--version", help="the workspace version, for write")
    args = ap.parse_args(argv)
    if args.mode == "write" and not args.version:
        ap.error("write needs --version")

    found = problems(args.folder, args.build, args.sha)
    if args.mode == "check":
        found += record_problems(args.folder, args.build, args.sha)
    record = args.folder / "build.json"
    if found:
        if args.mode == "write":
            record.unlink(missing_ok=True)
        for line in found:
            print(f"::error::{line}", file=sys.stderr)
        return 1
    if args.mode == "write":
        built = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%MZ")
        record.write_text(
            json.dumps(
                {
                    "build": args.build,
                    "sha": args.sha,
                    "version": args.version,
                    "built_at": built,
                    "assets": {n: sha256(args.folder / n) for n in sorted(ASSETS)},
                },
                indent=2,
            )
            + "\n"
        )
    print(record.read_text(), end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())

import contextlib
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import rolling_build as rb

SHA = "0123456789abcdef0123456789abcdef01234567"
BUILD = 42


def apk(path, name, entries):
    with zipfile.ZipFile(path / name, "w") as z:
        for entry, data in entries.items():
            z.writestr(entry, data)
        for lib in rb.LIBRARIES[name]:
            z.writestr(lib, b"\x7fELF")


def good_build(path, sha=SHA, build=BUILD, watch_hash=None):
    for name in rb.WINDOWS:
        (path / name).write_bytes(b"MZ" + name.encode())
    manifest = "".join(f"{s}\0" for s in (f"build-{build}", f"sha-{sha}")).encode("utf-16le")
    apk(path, rb.WATCH, {"AndroidManifest.xml": manifest})
    watch_hash = watch_hash or hashlib.sha256((path / rb.WATCH).read_bytes()).hexdigest()
    dex = f"dex{sha}\0{watch_hash}\0".encode()
    apk(path, rb.PHONE, {"AndroidManifest.xml": b"x", "classes2.dex": dex, "classes.dex": b""})


class RollingBuild(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def run_mode(self, mode, sha=SHA, build=BUILD):
        self.err = io.StringIO()
        args = [mode, str(self.dir), "--build", str(build), "--sha", sha, "--version", "1.2.3"]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(self.err):
            return rb.main(args)

    def refused(self, *said, **kw):
        self.assertEqual(self.run_mode("write", **kw), 1)
        self.assertFalse((self.dir / "build.json").exists())
        for text in said:
            self.assertIn(text, self.err.getvalue())

    def test_a_whole_build_is_recorded_and_checks_out(self):
        good_build(self.dir)
        self.assertEqual(self.run_mode("write"), 0)
        record = json.loads((self.dir / "build.json").read_text())
        self.assertEqual((record["build"], record["sha"]), (BUILD, SHA))
        self.assertEqual(sorted(record["assets"]), sorted(rb.ASSETS))
        self.assertEqual(self.run_mode("check"), 0)

    def test_every_file_is_required(self):
        for name in rb.ASSETS:
            with self.subTest(name):
                good_build(self.dir)
                (self.dir / name).unlink()
                self.refused(f"{name}: missing")

    def test_a_build_that_never_arrived_is_refused(self):
        self.refused(*(f"{n}: missing" for n in rb.ASSETS))

    def test_an_unknown_file_is_refused(self):
        good_build(self.dir)
        (self.dir / "HookEcho-other.exe").write_bytes(b"MZ")
        self.refused("HookEcho-other.exe: not a file of this build")

    def test_files_of_another_commit_or_run_are_refused(self):
        good_build(self.dir)
        self.refused("not built from commit", "not from commit", sha="f" * 40)
        # A longer number starting with this one is another build.
        good_build(self.dir, build=425)
        self.refused("not from build build-42")

    def test_a_phone_paired_with_another_watch_file_is_refused(self):
        good_build(self.dir, watch_hash="a" * 64)
        self.refused("not built from this watch APK")

    def test_empty_and_truncated_files_are_refused(self):
        good_build(self.dir)
        (self.dir / rb.WINDOWS[0]).write_bytes(b"")
        phone = self.dir / rb.PHONE
        phone.write_bytes(phone.read_bytes()[:-30])
        self.refused("not a Windows executable", "not a readable APK")

    def test_an_apk_without_its_native_library_is_refused(self):
        good_build(self.dir)
        with zipfile.ZipFile(self.dir / rb.PHONE, "w") as z:
            z.writestr("AndroidManifest.xml", b"x")
        self.refused(f"{rb.PHONE}: no lib/arm64-v8a/libhookecho.so")

    def test_a_short_commit_is_refused(self):
        good_build(self.dir)
        self.refused("not a full commit id", sha=SHA[:7])

    def test_check_notices_a_file_replaced_after_publishing(self):
        good_build(self.dir)
        self.run_mode("write")
        (self.dir / rb.WINDOWS[1]).write_bytes(b"MZ something else")
        self.assertEqual(self.run_mode("check"), 1)
        self.assertIn("its files and hashes", self.err.getvalue())


if __name__ == "__main__":
    unittest.main()

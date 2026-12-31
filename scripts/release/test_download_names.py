"""Every file the docs, the site and the updaters tell someone to download is one a workflow publishes."""

import re
import unittest
from pathlib import Path

import rolling_build

ROOT = Path(__file__).resolve().parents[2]
FILE = re.compile(r"\b(?:HookEcho|hookecho)[\w.-]*\.(?:exe|msi|zip|apk|AppImage|deb)\b")
PLACES = (
    "README.md",
    "android/README.md",
    "android/wear/README.md",
    "docs/technical-reference.md",
    "site/src/content/docs/install.md",
    "site/src/content/docs/on-your-phone.md",
    "site/src/pages/download/index.astro",
    "crates/hookecho/src/self_update.rs",
    "android/wear/src/main/kotlin/io/hookecho/HookEcho/wear/UpdatePolicy.kt",
)


class DownloadNames(unittest.TestCase):
    def test_every_named_file_is_published(self):
        release = (ROOT / ".github/workflows/release.yml").read_text()
        # What goes on the rolling release: the `files:` of each publishing step.
        main = set()
        for block in re.findall(r"^ +files:((?: [^\s|]+\n)|(?: \|\n(?: {12,}\S+\n)+))", release, re.M):
            main |= {Path(line).name for line in block.replace("|", "").split()}
        self.assertGreaterEqual(len(main), 7, main)
        # hookecho.exe is what is inside the zip.
        published = main | set(rolling_build.ASSETS) | {"hookecho.exe"}
        for place in PLACES:
            named = set(FILE.findall((ROOT / place).read_text()))
            self.assertTrue(named, f"{place} names no download any more: take it off this list")
            with self.subTest(place):
                self.assertEqual(named - published, set())

    def test_the_updaters_look_where_the_workflow_publishes(self):
        workflow = (ROOT / ".github/workflows/wsv3-redesign-build.yml").read_text()
        app = (ROOT / "crates/hookecho/src/self_update.rs").read_text()
        tag = re.search(r'pub const TAG: &str = "([^"]+)"', app)[1]
        self.assertIn(f"gh release create {tag} ", workflow)


if __name__ == "__main__":
    unittest.main()

"""Verify delivery of both signed WFF APKs and their previews after assembling both clients."""
import unittest
from pathlib import Path
from zipfile import ZipFile
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parent
ANDROID = "{http://schemas.android.com/apk/res/android}"


def apk(module):
    return ROOT / module / f"build/outputs/apk/debug/{module}-debug.apk"


class GalleryIntegration(unittest.TestCase):
    def test_embedded_faces(self):
        with ZipFile(apk("wear")) as watch, ZipFile(apk("app")) as phone:
            self.assertEqual({p for p in watch.namelist() if p.endswith(".apk")},
                             {"assets/faces/face.apk", "assets/faces/tabico.apk"})
            for module in ("tabico", "face"):
                self.assertTrue(watch.read(f"assets/faces/{module}.apk") == apk(module).read_bytes())
                preview = ROOT / module / "src/main/res/drawable-nodpi/preview.png"
                for gallery in (watch, phone):
                    self.assertTrue(gallery.read(f"assets/{module}.png") == preview.read_bytes())
            self.assertFalse(any(p.endswith(".apk") for p in phone.namelist()))

    def test_delivery_and_install_boundaries(self):
        wear = ET.parse(ROOT / "wear/src/main/AndroidManifest.xml")
        for kind, name in (("receiver", ".FaceResult"), ("activity", ".FaceGallery")):
            node = wear.find(f"application/{kind}[@{ANDROID}name='{name}']")
            self.assertEqual(node.get(ANDROID + "exported"), "false")
        self.assertEqual({p.get(ANDROID + "name") for p in wear.findall("queries/package")},
                         {"io.hookecho.tabico", "io.hookecho.face"})
        listener = wear.find(f"application/service[@{ANDROID}name='.RelayListener']")
        self.assertIn("com.google.android.gms.wearable.REQUEST_RECEIVED",
                      {a.get(ANDROID + "name") for a in listener.findall("intent-filter/action")})
        shortcut = ET.parse(ROOT / "app/src/main/res/xml/shortcuts.xml").find("shortcut/intent")
        self.assertEqual(shortcut.get(ANDROID + "targetClass"), "io.hookecho.HookEcho.FacePicker")


if __name__ == "__main__":
    unittest.main()

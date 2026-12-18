"""Verify delivery of the signed WFF APKs and their previews after assembling both clients."""
import unittest
import json
from pathlib import Path
from zipfile import ZipFile
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parent
ANDROID = "{http://schemas.android.com/apk/res/android}"


STORIES = ("window", "loaf", "moon", "play", "gaze")
FACES = ("tabico", "face", *STORIES)


def apk(module):
    if module in STORIES:
        return ROOT / f"stories/build/outputs/apk/{module}/debug/stories-{module}-debug.apk"
    return ROOT / module / f"build/outputs/apk/debug/{module}-debug.apk"


class GalleryIntegration(unittest.TestCase):
    def test_embedded_faces(self):
        with ZipFile(apk("wear")) as watch, ZipFile(apk("app")) as phone:
            self.assertEqual({p for p in watch.namelist() if p.endswith(".apk")},
                             {f"assets/faces/{key}.apk" for key in FACES})
            for module in FACES:
                self.assertTrue(watch.read(f"assets/faces/{module}.apk") == apk(module).read_bytes())
                meta = json.loads(watch.read(f"assets/faces/{module}.json"))
                self.assertEqual(meta, json.loads(apk(module).with_name("output-metadata.json").read_text()))
                self.assertEqual(len(meta['elements']), 1)
                self.assertEqual(meta['elements'][0]['outputFile'], apk(module).name)
                src = ROOT / "stories/src" / module if module in STORIES else ROOT / module / "src/main"
                preview = src / "res/drawable-nodpi/preview.png"
                for gallery in (watch, phone):
                    self.assertTrue(gallery.read(f"assets/{module}.png") == preview.read_bytes())
            self.assertFalse(any(p.endswith(".apk") for p in phone.namelist()))

    def test_story_dials(self):
        for name in STORIES:
            with self.subTest(name=name), ZipFile(apk(name)) as package:
                self.assertFalse(any(p.endswith((".dex", ".so")) for p in package.namelist()))
                xml = ET.fromstring(package.read("res/raw/watchface.xml"))
                resources = {Path(p).stem for p in package.namelist() if "/drawable" in p}
                for el in xml.findall(".//*[@resource]"):
                    ref = el.get("resource")
                    if not ref.startswith("[COMPLICATION."):
                        self.assertIn(ref, resources)
                self.assertCountEqual([t.get("format") for t in xml.findall(".//TimeText")],
                                      ["hh", "mm", "ss"])
                self.assertIsNotNone(xml.find(".//BooleanConfiguration[@id='seconds']//TimeText[@format='ss']"))
                for art in ("story", "badge"):
                    part = xml.find(f".//Image[@resource='{art}']/..")
                    self.assertEqual(part.find("Launch").get("target"),
                                     "io.hookecho.HookEcho/io.hookecho.HookEcho.wear.MapActivity")
                slots = xml.findall("Scene/ComplicationSlot")
                self.assertEqual({slot.get("slotId") for slot in slots}, {"1", "2"})
                for slot in slots:
                    self.assertIsNotNone(slot.find("Variant[@mode='AMBIENT'][@value='0']"))
                    x, y, w, h = (int(slot.get(k)) for k in ("x","y","width","height"))
                    for u in (x, x+w):
                        for v in (y, y+h):
                            self.assertLess((u-228)**2 + (v-228)**2, 228**2)

    def test_delivery_and_install_boundaries(self):
        wear = ET.parse(ROOT / "wear/src/main/AndroidManifest.xml")
        for kind, name in (("receiver", ".FaceResult"), ("activity", ".FaceGallery")):
            node = wear.find(f"application/{kind}[@{ANDROID}name='{name}']")
            self.assertEqual(node.get(ANDROID + "exported"), "false")
        self.assertEqual({p.get(ANDROID + "name") for p in wear.findall("queries/package")},
                         {"io.hookecho.tabico", "io.hookecho.face"} |
                         {f"io.hookecho.tabico.{key}" for key in STORIES})
        listener = wear.find(f"application/service[@{ANDROID}name='.RelayListener']")
        self.assertIn("com.google.android.gms.wearable.REQUEST_RECEIVED",
                      {a.get(ANDROID + "name") for a in listener.findall("intent-filter/action")})
        shortcut = ET.parse(ROOT / "app/src/main/res/xml/shortcuts.xml").find("shortcut/intent")
        self.assertEqual(shortcut.get(ANDROID + "targetClass"), "io.hookecho.HookEcho.FacePicker")


if __name__ == "__main__":
    unittest.main()

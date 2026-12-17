"""Integration checks for the assembled HookEcho WFF debug APKs. Run after Gradle."""
import calendar
import itertools
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
ANDROID = "{http://schemas.android.com/apk/res/android}"
WEAR = "io.hookecho.HookEcho"


def bounds(slot):
    x, y, w, h = (int(slot.get(k)) for k in ("x", "y", "width", "height"))
    return x, y, x + w, y + h


class FaceIntegration(unittest.TestCase):
    def test_packages(self):
        wear = ET.parse(ROOT / "wear/src/main/AndroidManifest.xml")
        providers = {WEAR + "/" + WEAR + ".wear" + s.get(ANDROID + "name")
                     for s in wear.findall(".//service")
                     if any("SHORT_TEXT" in e.get(ANDROID + "value", "")
                            for e in s.findall("meta-data"))}
        for module, count in (("face", 6), ("tabico", 4)):
            with self.subTest(module=module):
                base = ROOT / module
                manifest = ET.parse(base / "src/main/AndroidManifest.xml")
                self.assertEqual(manifest.find("application").get(ANDROID + "hasCode"), "false")
                self.assertFalse(manifest.findall("uses-permission"))
                with ZipFile(base / f"build/outputs/apk/debug/{module}-debug.apk") as apk:
                    files = apk.namelist()
                    self.assertFalse(any(n.endswith((".dex", ".so")) for n in files))
                    face = ET.fromstring(apk.read("res/raw/watchface.xml"))
                    assets = {Path(n).stem for n in files if "/drawable" in n}
                    self.assertIn("preview", assets)
                    for el in face.findall(".//*[@resource]"):
                        resource = el.get("resource")
                        if resource.startswith("[COMPLICATION."):
                            self.assertIn(resource, {"[COMPLICATION.MONOCHROMATIC_IMAGE]",
                                                     "[COMPLICATION.SMALL_IMAGE]"})
                        else:
                            self.assertIn(resource, assets)
                    for font in face.findall(".//Font"):
                        if font.get("family") != "SYNC_TO_DEVICE":
                            self.assertIn("res/font/" + font.get("family") + ".ttf", files)
                slots = face.findall(".//ComplicationSlot")
                self.assertEqual(len(slots), count)
                self.assertEqual(len({s.get("slotId") for s in slots}), count)
                for slot in slots:
                    policy = slot.find("DefaultProviderPolicy")
                    if "primaryProvider" in policy.attrib:
                        self.assertIn(policy.get("primaryProvider"), providers)
                    self.assertIsNotNone(slot.find('Variant[@mode="AMBIENT"][@value="0"]'))
                    x, y, right, bottom = bounds(slot)
                    self.assertLess(((x + right) / 2 - 228)**2 + ((y + bottom) / 2 - 228)**2, 228**2)
                for a, b in itertools.combinations(map(bounds, slots), 2):
                    self.assertTrue(a[2] <= b[0] or b[2] <= a[0] or a[3] <= b[1] or b[3] <= a[1])
                self.assertIsNotNone(face.find(f'.//Launch[@target="{WEAR}"]'))

    def test_tabico_slots(self):
        face = ET.parse(ROOT / "tabico/src/main/res/raw/watchface.xml")
        slots = {s.get("slotId"): s for s in face.findall(".//ComplicationSlot")}
        # IDs 1 and 2 carry over assignments from Tabico 1.0.
        self.assertTrue(slots["1"].find("DefaultProviderPolicy").get("primaryProvider")
                        .endswith(".ChanceComplication"))
        for slot_id, provider in [("2", "STEP_COUNT"), ("3", "WATCH_BATTERY"), ("4", "EMPTY")]:
            self.assertEqual(slots[slot_id].find("DefaultProviderPolicy")
                             .get("defaultSystemProvider"), provider)
        for slot in slots.values():
            x, y, right, bottom = bounds(slot)
            for u, v in itertools.product((x, right), (y, bottom)):
                self.assertLess((u - 228)**2 + (v - 228)**2, 228**2)
            kinds = {c.get("type"): c for c in slot.findall("Complication")}
            self.assertEqual(set(slot.get("supportedTypes").split()), set(kinds))
            for kind in ("SMALL_IMAGE", "MONOCHROMATIC_IMAGE"):
                self.assertEqual(kinds[kind].find(".//Image").get("resource"),
                                 f"[COMPLICATION.{kind}]")
            modes = kinds["SHORT_TEXT"].findall(".//ListOption")
            self.assertEqual({m.get("id") for m in modes}, {"pen", "device", "labeled"})
            for mode in modes:
                fields = {p.get("expression") for p in mode.findall(".//Parameter")}
                self.assertIn("[COMPLICATION.TEXT]", fields)
                self.assertEqual("[COMPLICATION.TITLE]" in fields, mode.get("id") == "labeled")

    def test_tabico_cat_and_styles(self):
        face = ET.parse(ROOT / "tabico/src/main/res/raw/watchface.xml")
        scene = face.find("Scene")
        for config in face.find("UserConfigurations"):
            choices = {opt.get("id") for opt in config}
            if choices:
                self.assertIn(config.get("defaultValue"), choices)
            if config.tag == "ListConfiguration":
                uses = scene.findall(f".//ListConfiguration[@id='{config.get('id')}']")
                self.assertTrue(uses)
                for use in uses:
                    self.assertEqual({opt.get("id") for opt in use}, choices)
        cats = scene.find(".//ListConfiguration[@id='cat']")
        for part in cats.findall(".//PartImage"):
            self.assertEqual(part.find("Launch").get("target"), WEAR)
        automatic = cats.find("ListOption[@id='auto_cat']/Condition")
        self.assertEqual(automatic.find("Expressions/Expression").text,
                         "[HOUR_0_23] >= 7 && [HOUR_0_23] < 21")
        self.assertEqual(automatic.find("Compare/PartImage/Image").get("resource"), "portrait")
        self.assertEqual(automatic.find("Default/PartImage/Image").get("resource"), "tabico")

    def test_calendar_and_time(self):
        root = ET.parse(ROOT / "tabico/src/main/res/raw/watchface.xml")
        labels = "".join(calendar.day_abbr) + "".join(calendar.month_abbr)
        for family, expected in (("note", labels + labels.upper() + "APM%"), ("chalk", "")):
            nodes = root.findall(f'.//BitmapFont[@name="{family}"]/Character')
            self.assertTrue(set(expected + "0123456789") <= {n.get("name") for n in nodes})
        self.assertEqual(["hh", "mm"], [e.get("format") for e in root.findall(".//TimeText")])


if __name__ == "__main__":
    unittest.main()

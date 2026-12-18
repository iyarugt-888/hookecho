"""Check actual shipped WFF scenes, condition coverage and animation frame data."""
import re
import unittest
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from check_gallery import FACES, apk
from motion.art import CATS, RADAR, SKIES
from motion.layers import BAND, POSITIONS


def match(condition, values):
    # Evaluate only the small equality and conjunction grammar used by these layers.
    expressions = {}
    for rule in condition.find("Expressions"):
        def clause(test):
            test = test.strip()
            if test.startswith("floor"):
                assert re.fullmatch(r"floor\(\[SECOND\] / 10\) == [0-5]", test)
                return values["SECOND"] // 10 == int(test[-1])
            neg, key, n = re.fullmatch(r"(!?)\[WEATHER\.([A-Z_]+)\](?: == (\d+))?", test).groups()
            value = values[key]
            return value == int(n) if n else bool(value) != bool(neg)
        expressions[rule.get("name")] = all(clause(t) for t in rule.text.split("&&"))
    return [b for b in condition.findall("Compare") if expressions[b.get("expression")]]


def images(branch):
    return [part.get("resource")[3:] for part in branch.findall(".//AnimatedImage")]


class Motion(unittest.TestCase):
    def test_modes(self):
        self.assertEqual(set(POSITIONS), set(FACES))
        for face in FACES:
            with self.subTest(face=face), ZipFile(apk(face)) as package:
                root = ET.fromstring(package.read("res/raw/watchface.xml"))
                layer = root.find("Scene/Group[@name='Moments']")
                self.assertIsNotNone(layer.find("Variant[@mode='AMBIENT'][@target='alpha'][@value='0']"))
                self.assertEqual(len(layer.findall(".//PartAnimatedImage")),
                                 len(root.findall(".//PartAnimatedImage")))
                for key in ("passive","sky"):
                    self.assertIsNotNone(root.find(
                        f"UserConfigurations/BooleanConfiguration[@id='{key}'][@defaultValue='TRUE']"))
                loop, sky = [layer.find(f"BooleanConfiguration[@id='{key}']/BooleanOption[@id='TRUE']/Condition")
                             for key in ("passive", "sky")]
                for second in range(60):
                    selected, = match(loop, {"SECOND":second})
                    self.assertEqual(images(selected)[0], (RADAR if face=="face" else CATS)[second//10])
                for available in (True, False):
                    for error in (True, False):
                        result = match(sky, {"IS_AVAILABLE":available,"IS_ERROR":error})
                        self.assertEqual(len(result), int(available and not error))
                cases = sky.find("Compare/Condition")
                expected = ["moon","cloudy","fog","downpour","blizzard","rain","snow","sun",
                            "thunder","sleet","flurry","drizzle","mist","partlynight","breeze"]
                seen = set()
                for daylight in (False, True):
                    if daylight:
                        expected[0], expected[13] = "sun","partly"
                    for code in [-1,0,16,999]:
                        self.assertFalse(match(cases, {"CONDITION":code, "IS_DAY":daylight}))
                    for code, kind in enumerate(expected,1):
                        selected, = match(cases, {"CONDITION":code, "IS_DAY":daylight})
                        self.assertEqual(images(selected), [kind,BAND[kind]])
                        seen.add(kind)
                self.assertEqual(seen,set(SKIES))

    def test_packaged_loops(self):
        for face in FACES:
            with self.subTest(face=face), ZipFile(apk(face)) as package:
                root = ET.fromstring(package.read("res/raw/watchface.xml"))
                for part in root.findall(".//PartAnimatedImage"):
                    self.assertIsNotNone(part.find("AnimationController[@play='ON_VISIBLE'][@repeat='TRUE']"))
                    ref = part.find("AnimatedImage[@format='WEBP']").get("resource")
                    data = package.read("res/drawable-nodpi-v4/" + ref + ".webp")
                    self.assertEqual(data[8:12], b"WEBP")
                    self.assertIn(b"ANIM",data)
                    self.assertGreaterEqual(data.count(b"ANMF"),8)
                    x,y,w,h = [int(part.get(k)) for k in ("x","y","width","height")]
                    for slot in root.findall("Scene/ComplicationSlot"):
                        a,b,c,d = [int(slot.get(k)) for k in ("x","y","width","height")]
                        self.assertTrue(x+w <= a or y+h <= b or a+c <= x or b+d <= y, ref)


if __name__ == '__main__':
    unittest.main()

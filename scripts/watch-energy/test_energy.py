import argparse
import copy
import io
import json
import os
import shlex
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import energy

FAKE = f"{shlex.quote(sys.executable)} {shlex.quote(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'fake_adb.py'))}"


class EnergyTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.state = os.path.join(tmp.name, "state.json")
        os.environ["FAKE_ADB"] = self.state
        self.addCleanup(os.environ.pop, "FAKE_ADB", None)

    def sleep(self, s):
        with open(self.state) as f:
            o = json.load(f)
        with open(self.state, "w") as f:
            json.dump(dict(o, t=o["t"] + s), f)

    def go(self, arm="enabled", minutes=120, sample=15, **has):
        with open(self.state, "w") as f:
            json.dump(dict(t=0, arm=arm, **has), f)
        args = argparse.Namespace(scenario="idle", arm=arm, minutes=minutes, sample=sample, period=15, note="")
        return energy.run(energy.Watch(FAKE, "a-serial-number"), args, self.sleep)

    def test_a_run_holds_only_this_app(self):
        r = self.go()
        self.assertEqual(r["seconds"], 7200)
        self.assertEqual((r["app"]["rx_bytes"], r["app"]["tx_bytes"]), (8 * 61900, 8 * 4300))
        self.assertEqual(sum(r["app"]["jobs"].values()), 8)
        self.assertEqual(r["app"]["wakelock_ms"], 32000)
        self.assertEqual((r["app"]["device_wakeups"], r["app"]["screen_on_ms"]), (16, 144000))
        self.assertAlmostEqual(r["charge"]["mah"], 18)
        self.assertEqual((r["thermal"]["events"], r["thermal"]["max_celsius"]), (1, 30.2))
        self.assertEqual(r["location"], dict(fixes=3, active_s=12))
        self.assertEqual(r["updates"]["missed"], 0)
        text = json.dumps(r)
        for private in ("a-serial-number", "com.example.other", "99999999"):
            self.assertNotIn(private, text)

    def test_missed_updates_are_counted(self):
        u = self.go(skip=[2, 3, 6])["updates"]
        self.assertEqual((u["expected"], u["missed"], u["longest_gap_s"]), (8, 3, 2700))
        # Nothing at all came: every one was missed, and that is not a good result for the battery.
        self.assertEqual(self.go(arm="baseline")["updates"]["missed"], 8)

    def test_giving_up_is_not_an_update(self):
        def end(at, result, ident="a"): return (at, ident, "RefreshWorker", result)
        u = energy.updates({end(10, "RETRY"), end(40, "RETRY"), end(100, "SUCCESS"), end(1000, "SUCCESS")}, 900, 0, 1800)
        self.assertEqual((u["updates"], u["uncertain"], u["missed"], u["retries"]), (1, 1, 1, 2))

    def test_power_and_changed_settings_end_a_run(self):
        for has, words in ((dict(powered_at=0), "on power"), (dict(powered_at=3000), "during the run"), (dict(saver_at=4000), "saver")):
            with self.assertRaisesRegex(energy.Trouble, words):
                self.go(**has)

    def test_out_of_reach_is_written_down(self):
        r = self.go(offline=[1700, 3000])
        self.assertTrue(r["problems"])
        self.assertEqual(r["updates"]["missed"], 0, "what was logged meanwhile is still read")
        self.assertEqual(self.go(offline=[7000, 7500])["seconds"], 7500, "nor is a run lost at its end")

    def test_only_matched_runs_are_compared(self):
        a, b = self.go("baseline"), self.go("enabled")
        rows, notes = energy.compare([a, b])
        self.assertAlmostEqual(dict((r[0], r[3]) for r in rows)["charge used, mAh"], 4)
        self.assertTrue(any("No battery verdict" in n for n in notes) and any("scale it to a day" in n for n in notes))
        other = copy.deepcopy(b)
        other["device"]["app_build"] = "0.9.1"
        for wrong, words in (([a], "Both"), ([a, dict(b, minutes=60)], "minutes"), ([a, other], "app_build"),
                             ([a, dict(b, seconds=600)], "lasted")):
            with self.assertRaisesRegex(energy.Trouble, words):
                energy.compare(wrong)
        energy.compare([a, other], build_change=True)
        blind = copy.deepcopy(b)
        blind["charge"]["mah"] = None
        self.assertIn("not given", energy.table(*energy.compare([a, blind])))

    def test_an_unknown_format_is_not_read_as_zero(self):
        with self.assertRaisesRegex(energy.Trouble, "format"):
            energy.checkin("10,0,l,new,1", 10123)
        row = '9,0,l,bt,0\n9,0,l,wr,"77 a, b,119 rtc",5,3'
        self.assertEqual(energy.checkin(row, 10123)["device_wakeups"], 3)
        with self.assertRaisesRegex(energy.Trouble, "not installed"):
            energy.package("Unable to find package")
        self.assertIsNone(energy.thermal("Can't find service"))

    def test_the_commands(self):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            self.assertEqual(energy.main(["selftest"]), 0)
            self.assertEqual(energy.main(["scenarios"]), 0)
            self.assertEqual(energy.main(["run", "--scenario", "idle", "--arm", "enabled", "--minutes", "1",
                                          "--out", __file__, "--yes"]), 2)
        self.assertIn("nothing about a watch", out.getvalue())
        self.assertIn("there already", err.getvalue())


if __name__ == "__main__":
    unittest.main()

import unittest

from playback import evaluate


class PlaybackTest(unittest.TestCase):
    def setUp(self):
        self.run_data = dict(passes=80, seconds=15, map_scan_changes=6, grid_scans_painted=6,
                             passes_3d_blank=0, passes_mixed_scans=0, passes_section_behind_map=0,
                             pass_ms={"p95": 400})

    def test_consistency_does_not_certify_speed(self):
        self.assertEqual(evaluate(self.run_data), (0.4, []))
        self.assertIn("below scan rate target", evaluate(self.run_data, 4)[1])

    def test_mixed_blank_and_delayed_passes_fail_independently(self):
        for key in ("passes_mixed_scans", "passes_3d_blank", "passes_section_behind_map"):
            self.assertIn(key, evaluate(dict(self.run_data, **{key: 1}))[1])

    def test_missing_changes_and_short_runs_fail(self):
        for updates in (dict(seconds=1), dict(grid_scans_painted=2),
                        dict(map_scan_changes=0, grid_scans_painted=0)):
            self.assertTrue(evaluate(dict(self.run_data, **updates))[1])

    def test_malformed_values_fail(self):
        for updates in (dict(seconds=float("nan")), dict(passes_3d_blank=-1),
                        dict(passes=0), dict(map_scan_changes=True)):
            with self.assertRaises(ValueError):
                evaluate(dict(self.run_data, **updates))

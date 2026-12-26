import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from live_presentation import UNMEASURED, summarize


def row(phase, seen_us, gpu_us=50_000):
    return {"phase": phase, "identity": {"receiver_pane": 0}, "receipt_to_gpu_callback_us": gpu_us,
            "receipt_to_visible_presentation_us": seen_us,
            "visible_not_before_us": None if seen_us is None else seen_us - 3000,
            "surface_generation": None if seen_us is None else 1,
            "presentation_unavailable_reason": None if seen_us else "drawn, but no frame showing it was on the screen"}


class Summary(unittest.TestCase):
    def test_gpu_completion_never_stands_in_for_a_frame_that_was_seen(self):
        rows = [row("steady", 100_000)] * 19 + [row("steady", None)]
        rows += [row("covered but for an edge", None)] * 8
        report = summarize([({"run": 1}, rows)])
        x11 = next(t for t in report["platforms"].values() if isinstance(t, dict))
        self.assertEqual((x11["revisions"], x11["seen"], x11["gpu_done"]), (20, 19, 20))
        self.assertEqual(sum(x11["missing"].values()), 1)
        self.assertEqual(x11["p50_ms"], 100)
        self.assertIsNone(x11["p95_ms"], "19 samples cannot hold one above p95")
        away = report["window_away"]
        self.assertEqual((away["seen"], away["gpu_done"], away["p50_ms"]), (0, 8, None))

    def test_platforms_nobody_watched_are_listed_as_not_measured(self):
        report = summarize([({}, [row("steady", 1000)])])
        for name in UNMEASURED:
            self.assertEqual(report["platforms"][name], "not measured")


if __name__ == "__main__":
    unittest.main()

import json
import pathlib
import tempfile
import unittest

from live_latency import load, percentile, pool


def row(volume, **changes):
    base = {
        "identity": {"site": "KTLX", "provider": "feed", "volume": volume,
                     "raw_acquisition": {"known_interval_unix_ms": [1000, 2000]}},
        "published_unix_ms": 6000, "first_byte_unix_ms": 7000, "accepted_unix_ms": 7500,
        "first_byte_to_complete_us": 20000, "decode_work_us": 5000,
        "receipt_to_accept_us": 30000, "receipt_to_gpu_callback_us": 60000,
        "receipt_to_visible_presentation_us": None,
    }
    return dict(base, **changes)


def stage(report, name):
    return next(s for s in report["stages"] if s["stage"] == name)


class LiveLatencyTest(unittest.TestCase):
    def test_small_samples_have_no_tail(self):
        self.assertIsNone(percentile([1.0], 50))
        self.assertIsNone(percentile(list(range(19)), 95))
        self.assertEqual(percentile(list(range(1, 101)), 99), 99)

    def test_unknown_stays_unknown(self):
        report = pool([({"site": "KTLX"}, [
            row("a"), row("b", first_byte_unix_ms=None, published_unix_ms=None),
            row("c", identity={"site": "KTLX", "provider": "feed", "volume": "c",
                               "raw_acquisition": None})])])
        self.assertEqual(stage(report, "last_radial_to_first_byte")["samples"], 1)
        self.assertEqual(stage(report, "published_to_first_byte")["not_measured"], 1)
        self.assertEqual(stage(report, "receipt_to_visible_presentation")["samples"], 0)
        self.assertIsNone(stage(report, "receipt_to_visible_presentation")["p50_ms"])

    def test_an_unknown_radial_clock_is_not_a_delay(self):
        raw = {"known_interval_unix_ms": [1000, 2000], "unknown_clock_radials": 1}
        report = pool([({"site": "KTLX"}, [row("a", identity={
            "site": "KTLX", "provider": "feed", "volume": "a", "raw_acquisition": raw})])])
        for name in ("last_radial_to_published", "last_radial_to_first_byte", "last_radial_to_accept"):
            self.assertEqual(stage(report, name)["samples"], 0)

    def test_deliveries_are_summed_and_present_is_not_visible(self):
        runs = []
        for count in (1, 2):
            with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as f:
                lines = [{"run": {"site": "KTLX"}}, row(f"v{count}", receipt_to_present_returned_us=9000),
                         {"deliveries": {"rejected_older": count, "source_changes": 1}}]
                f.write("\n".join(map(json.dumps, lines)))
            runs.append(load(pathlib.Path(f.name)))
            pathlib.Path(f.name).unlink()
        report = pool(runs)
        self.assertEqual(report["deliveries"], {"rejected_older": 3, "source_changes": 2})
        self.assertEqual(stage(report, "receipt_to_present_returned")["samples"], 2)
        self.assertEqual(stage(report, "receipt_to_visible_presentation")["samples"], 0)

    def test_repeats_do_not_inflate_the_count(self):
        runs = [({"site": "KTLX"}, [row("a"), row("b")]), ({"site": "KTLX"}, [row("b")])]
        report = pool(runs, target=3)
        self.assertEqual(report["observations"], 2)
        self.assertEqual(report["repeated_observations_dropped"], 1)
        self.assertFalse(report["target_met"])

    def test_clock_disagreement_is_not_clamped(self):
        report = pool([({"site": "KTLX"}, [row(v, published_unix_ms=9000) for v in "ab"])])
        self.assertEqual(stage(report, "published_to_first_byte")["negative_samples"], 2)
        self.assertEqual(stage(report, "published_to_first_byte")["p50_ms"], -2000)


if __name__ == "__main__":
    unittest.main()

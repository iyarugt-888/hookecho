import unittest
from scorecard import assess, DIMENSIONS


class ScorecardTest(unittest.TestCase):
    def setUp(self):
        self.record = dict(scores=dict.fromkeys(DIMENSIONS, 9.2), revision="838a07d",
                           reviewer="fixture", evidence=["README.md"], critical_open=False)

    def test_no_guessing_or_rounding_up(self):
        self.assertEqual(assess("models", {})[0], None)
        self.assertEqual(assess("models", self.record)[1], "pass")
        self.record["scores"]["verification"] = 9.1
        self.assertEqual(assess("models", self.record)[1], "below target")

    def test_missing_proof_and_blockers(self):
        for category in ("wear", "storm-analysis"):
            self.assertIsNone(assess(category, self.record)[0])
        self.record["critical_open"] = True
        self.assertIsNone(assess("models", self.record)[0])

    def test_higher_bars_and_invalid_inputs(self):
        for category in ("value", "archive"):
            self.assertEqual(assess(category, self.record)[1], "below target")
        self.record["scores"]["correctness"] = float("nan")
        with self.assertRaises(ValueError):
            assess("models", self.record)

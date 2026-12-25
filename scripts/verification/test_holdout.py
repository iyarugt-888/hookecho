import json
import os
import re
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import holdout  # noqa: E402
import stratify  # noqa: E402


def row(t0, t1, b, e, ident, kind="Tornado", ef="EF1", episode="1", storm="unlabelled", basis=""):
    return {"id": ident, "episode": episode, "kind": kind, "t0": t0, "t1": t1, "b": b, "e": e, "ef": ef,
            "type": storm, "basis": basis, "quote": ""}


def window(scanned, marks, truths=None):
    rows = [{"detector": "tornado_marker", "minute": str(m), "lon": str(p[0]), "lat": str(p[1]),
             "track_id": track, "matched_truths": truth, "tier": tier} for m, p, track, truth, tier in marks]
    return {"requested": "KTLX 2026-05-01 00:00", "scanned": scanned, "rows": rows, "truths": truths or {}}


SITE = (-97.0, 35.0)
HERE, FAR = (-97.3, 35.3), (-96.0, 35.9)
EVERY = (lambda r: True)


class Truth(unittest.TestCase):
    def test_a_tornado_in_two_counties_is_one(self):
        a = row(100, 110, (-97.5, 35.0), (-97.4, 35.1), "a", ef="EF1")
        b = row(110, 120, (-97.4, 35.1), (-97.3, 35.2), "b", ef="EF3", storm="qlcs", basis="event")
        other = row(110, 118, (-96.0, 35.1), (-95.9, 35.2), "c")
        got = holdout.join_counties([b, other, a])
        self.assertEqual([t["ids"] for t in got], [["a", "b"], ["c"]])
        self.assertEqual((got[0]["t0"], got[0]["t1"], got[0]["ef"], got[0]["type"]), (100, 120, "EF3", "qlcs"))

    def test_storm_types_come_from_the_words(self):
        f = holdout.storm_type
        self.assertEqual(f("Embedded in a quasi-linear convective system.", "supercells"),
                         ("qlcs", "event", "quasi-linear"))
        self.assertEqual(f("Trees down.", "Supercell storms formed")[:2], ("supercell", "episode"))
        self.assertEqual(f("", "A squall line and supercells")[0], "mixed")
        self.assertEqual(f("Trees along a line of fences", "")[0], "unlabelled")


class Scoring(unittest.TestCase):
    def test_counts_leads_and_censoring(self):
        t = holdout.join_counties([row(130, 140, HERE, HERE, "a")])
        scans = [100, 110, 120, 130, 140]
        marks = [(110, (-97.6, 35.3), "1", "", "x"),   # its track, before it is near
                 (120, HERE, "1", "", "x"), (130, HERE, "1", "", "x"),
                 (120, FAR, "2", "", "x"), (130, FAR, "3", "LSR", "x")]
        c, hours, (o,) = holdout.score_window(window(scans, marks), t, SITE, holdout.SETTINGS, EVERY)
        self.assertEqual((c["detections"], c["false"], c["only_reported"]), (5, 2, 1))
        self.assertEqual((c["episodes"], c["false_episodes"]), (3, 1))
        self.assertAlmostEqual(hours, 50 / 60)
        self.assertEqual((o["lead"], o["censored"], o["track_lead"], o["track_censored"]), (10, False, 20, False))
        marks[0] = (100, (-97.6, 35.3), "1", "", "x")
        _, _, (o,) = holdout.score_window(window(scans, marks), t, SITE, holdout.SETTINGS, EVERY)
        self.assertEqual((o["track_lead"], o["track_censored"]), (30, True))

    def test_a_tornado_between_scans_is_not_a_miss(self):
        t = holdout.join_counties([row(120, 122, HERE, HERE, "a")])
        c, _, outcomes = holdout.score_window(window([100, 140], []), t, SITE, holdout.SETTINGS, EVERY)
        self.assertEqual((outcomes, c["not_scanned"]), ([], 1))

    def test_reports_that_repeat_a_tornado_are_counted_as_repeats(self):
        t = holdout.join_counties([row(130, 140, HERE, HERE, "a")])
        rep = {"kind": "tornado_report", "lon": HERE[0], "lat": HERE[1], "minute": 131}
        lost = {**rep, "lon": FAR[0], "lat": FAR[1]}
        c, _, outcomes = holdout.score_window(
            window([120, 130, 140], [], {"1": rep, "2": rep, "3": rep, "4": lost}), t, SITE,
            holdout.SETTINGS, EVERY)
        self.assertEqual((len(outcomes), c["truth_rows"], c["duplicate_truth_rows"],
                          c["truth_rows_without_a_tornado"]), (1, 4, 2, 1))

    def test_kaplan_meier(self):
        km = holdout.kaplan_meier_median
        self.assertEqual(km([(1, False), (2, False), (3, False)]), 2)
        self.assertEqual(km([(1, True), (2, False), (9, False)]), 2)
        self.assertIsNone(km([(1, False), (5, True), (5, True)]))
        self.assertIsNone(km([]))

    def test_a_missed_tornado_counts_against_every_lead(self):
        def o(found, lead, room):
            return {"found": found, "track_lead": lead, "lead": lead, "room": room, "censored": False,
                    "track_censored": False}
        s = holdout.summarise([("d", {"windows": 1}, 1.0, [o(True, 12, 30), o(False, None, 30), o(True, 3, 3)])],
                              "t", holdout.SETTINGS)
        self.assertEqual((s["warned"]["10"]["value"], s["warned"]["10"]["eligible"]), (0.5, 2))
        self.assertEqual(s["warned"]["0"]["eligible"], 3)


class Draw(unittest.TestCase):
    def test_only_a_lost_request_is_run_again(self):
        out = [("KFFC 2026-03-12 09:15", "error sending request for url (https://x): reset by peer"),
               ("KLIX 2026-03-12 00:50", "no volumes for KLIX from 2026-03-12 00:50:00 UTC")]
        self.assertEqual(holdout.lost_requests(out), ["KFFC 2026-03-12 09:15"])

    def test_one_day_with_every_tornado_gets_no_interval(self):
        days = [{"k": 1, "n": 20}] + [{"k": 0, "n": 0}] * 9
        def total(ds):
            return sum(d["k"] for d in ds), sum(d["n"] for d in ds)
        got = holdout.with_interval(days, lambda ds: holdout.stratify.ratio(*total(ds)),
                                    lambda ds: (*total(ds), False), "t", {"bootstrap_replicates": 200})
        self.assertEqual((got["value"], got["ci95"]), (0.05, None))

    def test_no_radar_day_twice_and_no_consulted_day(self):
        sites = {"KAAA": (-97.0, 35.0), "KBBB": (-90.0, 35.0)}
        events = []
        for d in range(60):
            t = 1440 * d + 1080
            if d % 3 != 2:
                events += [row(t + i, t + i, HERE, HERE, f"w{d}-{i}", kind="Hail") for i in range(5)]
            if d % 3 == 0:
                events.append(row(t, t + 5, HERE, HERE, f"t{d}", storm="qlcs"))
        settings = {**holdout.SETTINGS, "designs": [["severe", 5, 20, 8], ["quiet", 5, 0, 8],
                                                   ["nontornadic", 5, 20, 8], ["qlcs", 5, 35, 12]]}
        args = (events, holdout.join_counties(events), sites, {"1970-01-04"}, settings)
        drawn, sizes = holdout.draw_windows(*args)
        self.assertEqual((drawn, sizes), holdout.draw_windows(*args), "the same draw twice")
        keys = [(p["window"][:4], stratify.convective_day(stratify.parse_window(p["window"])))
                for picks in drawn.values() for p in picks]
        self.assertEqual(len(keys), 20)
        self.assertEqual(len(set(keys)), 20)
        self.assertNotIn("1970-01-04", {d for _, d in keys})
        self.assertTrue(all(p["type"] == "qlcs" for p in drawn["qlcs"]))

    def test_the_committed_draw_is_disjoint_from_the_corpus(self):
        path = os.path.join(holdout.OUT, "protocol.json")
        if not os.path.exists(path):
            self.skipTest("nothing drawn")
        with open(path, encoding="utf-8") as f:
            protocol = json.load(f)
        self.assertEqual(protocol["manifests_sha256"], holdout.manifest_digest())
        with open(os.path.join(stratify.HERE, "provenance.json"), encoding="utf-8") as f:
            corpus = stratify.corpus_manifests(json.load(f))
        used = {stratify.convective_day(stratify.parse_window(w)) for ws in corpus.values() for w in ws}
        used |= set(protocol["excluded_convective_days_of_the_year"])
        seen = set()
        for design, *_ in protocol["settings"]["designs"]:
            for w in stratify.read_manifest(os.path.join(holdout.OUT, f"backtest-{design}.txt")):
                day = stratify.convective_day(stratify.parse_window(w))
                self.assertNotIn(day, used)
                self.assertNotIn((w[:4], day), seen)
                seen.add((w[:4], day))
                self.assertTrue(re.match(r"K[A-Z]{3} 2026-", w))


if __name__ == "__main__":
    unittest.main()

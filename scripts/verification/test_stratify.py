"""python -m unittest discover -s scripts/verification -p test_stratify.py"""

import copy
import csv
import json
import os
import random
import tempfile
import unittest

import stratify

FIELDS = ["event", "detector", "tier", "range_km", "minute", "final_score", "track_id", "matched_truths"]
PROVENANCE = {
    "manifests": {"dev": {"design": "random_severe_day"}, "early": {"design": "early", "same_events_as": "dev"},
                  "new": {"design": "random_severe_day"}},
    "groups": {"tuning": ["dev"]},
    "rules": {"bar": {"consulted": ["@tuning"]}},
    "detectors": {"tornado_marker": ["bar"]},
}


def row(minute, range_km, truths="", track="1", tier="Tornado possible", score=0.4, detector="tornado_marker"):
    return {"detector": detector, "tier": tier, "range_km": str(range_km), "minute": str(minute),
            "final_score": str(score), "track_id": track, "matched_truths": truths}


def truth(minute, range_km, kind="tornado_report"):
    return {"kind": kind, "lon": 0.0, "lat": 0.0, "minute": minute, "range_km": range_km}


def window(requested, rows=(), truths=None, scanned=(0, 5, 10, 15, 20, 25), **extra):
    """A window whose rows, truths and scans are given in minutes from its start."""
    t0 = stratify.parse_window(requested)
    t0 = t0.toordinal() * 1440 + t0.hour * 60 + t0.minute
    rows = [{**r, "minute": str(int(r["minute"]) + t0)} for r in rows]
    truths = {i: {**t, "minute": t["minute"] + t0} for i, t in (truths or {}).items()}
    scanned = [m + t0 for m in scanned]
    return {"requested": requested, "label": requested, "left_out": None, "radar": [0, 0],
            "volumes_listed": len(scanned), "scanned": list(scanned), "dual_pol_volumes": len(scanned),
            "sounding": "OUN", "hrrr_hours": None, "survey_error": None, "tornado_reports_unscanned": 0,
            "truths": truths, "rows": rows, **extra}


CONFIG = {"volumes": 6, **stratify.SHIPPED, "llsd_azimuthal_km": 1.5}


def report(exports, manifests=None, storm_types=None, **kw):
    manifests = manifests or {m: [w["requested"] for w in exports.get(m, ())] for m in PROVENANCE["manifests"]}
    loaded = {m: (CONFIG, ws, [], []) for m, ws in exports.items()}
    return stratify.build(loaded, manifests, PROVENANCE, storm_types or {}, **{"replicates": 200, **kw})


def pick(rep, role="held_out", by="all", stratum="all", point="marker, any tier"):
    found = [r for r in rep["results"]
             if (r["role"], r["by"], r["stratum"], r["point"]) == (role, by, stratum, point)]
    assert len(found) == 1, found
    return found[0]


def many(n):
    """n windows on n days: a hit at 20 km 10 minutes ahead, a miss at 120 km, a false alarm at 80."""
    return [window(f"KAAA 2020-05-{i + 1:02d} 20:00",
                   [row(10, 20, "r0", "1"), row(15, 21, "r0", "1"), row(15, 80, "", "2")],
                   {"r0": truth(20, 20), "r1": truth(20, 120)}) for i in range(n)]


class Counting(unittest.TestCase):
    def test_every_statistic_from_hand_counted_events(self):
        r = pick(report({"new": many(6)}))
        self.assertEqual([r[k] for k in ("days", "windows", "truths", "found", "detections", "false")],
                         [6, 6, 12, 6, 18, 6])
        self.assertEqual((r["episodes"], r["false_episodes"]), (12, 6))
        self.assertAlmostEqual(r["pod"]["value"], 0.5)
        self.assertAlmostEqual(r["far"]["value"], 1 / 3)
        self.assertAlmostEqual(r["csi"]["value"], 6 / 18)
        self.assertAlmostEqual(r["radar_hours"], 3.0)
        self.assertAlmostEqual(r["false_per_hour"]["value"], 2.0)
        self.assertEqual((r["median_lead_min"]["value"], r["leads"], r["leads_full"]), (10, 6, 6))

    def test_misses_are_placed_by_the_truths_range_and_false_alarms_by_their_own(self):
        rep = report({"new": many(6)})
        band = lambda b: pick(rep, by="distance", stratum=b)
        self.assertEqual((band("0-30 km")["pod"]["value"], band("0-30 km")["far"]["value"]), (1, 0))
        self.assertEqual((band("60-100 km")["truths"], band("60-100 km")["false"]), (0, 6))
        self.assertIsNone(band("60-100 km")["pod"]["value"])
        self.assertEqual((band("100-150 km")["pod"]["value"], band("100-150 km")["detections"]), (0, 0))
        self.assertIsNone(band("100-150 km")["far"]["value"])
        for k in ("truths", "found", "detections", "false"):
            self.assertEqual(sum(band(b)[k] for _, _, b in stratify.BANDS), pick(rep)[k])

    def test_storm_types_partition_the_windows_and_unlabelled_is_named(self):
        ws = many(6)
        rep = report({"new": ws}, storm_types={ws[0]["requested"]: "line"})
        self.assertEqual(pick(rep, by="storm_type", stratum="line")["windows"], 1)
        self.assertEqual(pick(rep, by="storm_type", stratum="unlabelled")["windows"], 5)

    def test_an_archive_outage_is_not_radar_time(self):
        self.assertAlmostEqual(stratify.scanned_hours([0, 5, 10, 200]), (5 + 5 + 15 + 5) / 60)
        self.assertAlmostEqual(stratify.scanned_hours([7]), 5 / 60)
        self.assertEqual(stratify.scanned_hours([]), 0)

    def test_leads_without_a_full_window_of_scanning_are_told_apart(self):
        w = window("KAAA 2020-05-01 20:00", [row(0, 20, "r0")], {"r0": truth(5, 20)})
        r = pick(report({"new": [w]}))
        self.assertEqual((r["median_lead_min"]["value"], r["leads"], r["leads_full"]), (5, 1, 0))
        self.assertIsNone(r["median_lead_full_min"]["value"])

    def test_hail_truth_does_not_count_against_a_tornado_detector(self):
        w = window("KAAA 2020-05-01 20:00", truths={"h0": truth(5, 20, "hail_report")})
        self.assertEqual(pick(report({"new": [w]}))["truths"], 0)

    def test_overlapping_windows_of_one_radar_count_once(self):
        a, b = many(1)[0], many(1)[0]
        b["requested"] = "KAAA 2020-05-01 20:10"
        other = {**many(1)[0], "requested": "KBBB 2020-05-01 20:05"}
        rep = report({"new": [b, other, a]})
        self.assertEqual(rep["overlapping_windows_dropped"],
                         [{"design": "random_severe_day", "dropped": b["requested"], "overlaps": a["requested"]}])
        self.assertEqual(pick(rep)["windows"], 2)


class Uncertainty(unittest.TestCase):
    def test_intervals_resample_days_not_rows(self):
        # 20 rows, all on one day: no interval, however many rows.
        w = window("KAAA 2020-05-01 20:00", [row(5, 20, "", str(i)) for i in range(20)] + [row(5, 9, "r0")],
                   {"r0": truth(5, 9), "r1": truth(5, 9)})
        r = pick(report({"new": [w]}))
        self.assertEqual((r["pod"]["ci95"], r["pod"]["ci_method"]), (None, "too_few_days"))

    def test_identical_days_have_no_width_and_varying_days_do(self):
        self.assertEqual(pick(report({"new": many(6)}))["pod"]["ci95"], [0.5, 0.5])
        ws = many(6)
        ws[0]["rows"] = []
        lo, hi = pick(report({"new": ws}))["pod"]["ci95"]
        self.assertTrue(lo < 5 / 12 < hi)

    def test_zero_is_bounded_not_certain(self):
        quiet = [window(f"KAAA 2020-05-{i + 1:02d} 20:00") for i in range(6)]
        r = pick(report({"new": quiet}))
        self.assertEqual(r["false_per_hour"]["ci_method"], "poisson_exact")
        self.assertAlmostEqual(r["false_per_hour"]["ci95"][1], 3.6889 / 3, places=3)
        for m in ("pod", "far", "csi", "median_lead_min"):
            self.assertIsNone(r[m]["value"])
        lo, hi = stratify.wilson(0, 10)
        self.assertAlmostEqual(lo, 0)
        self.assertAlmostEqual(hi, 0.2775, places=4)

    def test_a_statistic_resting_on_few_days_has_no_interval_however_many_days_ran(self):
        # Truths on four of twenty days: POD has no interval, false alarms per hour do.
        ws = many(4) + [window(f"KAAA 2020-06-{i + 1:02d} 20:00", [row(5, 80)]) for i in range(16)]
        r = pick(report({"new": ws}))
        self.assertEqual(r["days"], 20)
        for m in ("pod", "median_lead_min", "median_lead_full_min"):
            self.assertEqual((r[m]["ci95"], r[m]["ci_method"]), (None, "too_few_days"), m)
        for m in ("far", "csi", "false_per_hour"):
            self.assertEqual(r[m]["ci_method"], "bootstrap", m)

    def test_false_episodes_are_undefined_not_zero_for_a_detector_without_tracks(self):
        provenance = {**PROVENANCE, "detectors": {**PROVENANCE["detectors"], "tornado_id": [], "debris": []}}
        ws = [window(f"KAAA 2020-05-{i + 1:02d} 20:00") for i in range(6)]
        loaded = {"new": (CONFIG, ws, [], [])}
        manifests = {m: [w["requested"] for w in ws] if m == "new" else [] for m in PROVENANCE["manifests"]}
        rep = stratify.build(loaded, manifests, provenance, {}, replicates=50)
        r = pick(rep, point="debris >= 0.6")
        self.assertEqual((r["false_per_hour"]["value"], r["false_episodes_per_hour"]["ci_method"]),
                         (0, "no_tracks"))
        self.assertEqual(pick(rep)["false_episodes_per_hour"]["value"], 0)

    def test_the_originals_drawn_tier_and_its_score_bar_are_separate_points(self):
        provenance = {**PROVENANCE, "detectors": {**PROVENANCE["detectors"], "tornado_id": []}}
        rows = [row(5, 20, "", "", "Tornado debris", 0.5, "tornado_id"),
                row(5, 40, "", "", "Tornado likely", 0.7, "tornado_id")]
        w = window("KAAA 2020-05-01 20:00", rows)
        manifests = {m: [w["requested"]] if m == "new" else [] for m in PROVENANCE["manifests"]}
        rep = stratify.build({"new": (CONFIG, [w], [], [])}, manifests, provenance, {}, replicates=50)
        self.assertEqual([pick(rep, point=p)["detections"] for p in
                          ("original ID, any tier", "original ID, Likely+", "original ID >= 0.6")], [2, 2, 1])

    def test_weighted_median_matches_the_repeated_list(self):
        import statistics
        rng = random.Random(1)
        for _ in range(200):
            pairs = sorted((rng.randrange(-9, 9), i) for i in range(rng.randrange(1, 8)))
            w = [rng.randrange(3) for _ in pairs]
            flat = [x for x, i in pairs for _ in range(w[i])]
            self.assertEqual(stratify.weighted_median(pairs, w), statistics.median(flat) if flat else None)


class Splits(unittest.TestCase):
    def test_development_and_held_out_are_never_pooled(self):
        dev = [{**w, "requested": w["requested"].replace("KAAA", "KBBB")} for w in many(6)]
        rep = report({"new": many(6), "dev": dev})
        self.assertEqual((pick(rep)["windows"], pick(rep, role="development")["windows"]), (6, 6))
        split = rep["splits"]["tornado_marker"]
        self.assertEqual((split["consulted_manifests"], split["held_out_manifests"]), (["dev", "early"], ["new"]))
        self.assertEqual(split["held_out_windows_sharing_a_date_with_development"], 6)

    def test_a_shared_radar_day_is_development_even_if_the_other_window_did_not_run(self):
        ws = many(6)
        rep = report({"new": ws}, {"dev": ["KAAA 2020-05-02 11:00"], "early": [], "new": [w["requested"] for w in ws]})
        # 11Z on the 2nd is still the convective day of the 1st.
        self.assertEqual(rep["splits"]["tornado_marker"]["moved_to_development_for_a_shared_radar_day"],
                         ["KAAA 2020-05-01 20:00"])
        self.assertEqual(pick(rep)["windows"], 5)

    def test_no_held_out_events_is_said(self):
        text = stratify.to_markdown(report({"dev": many(6)}))
        self.assertIn("No held-out events for: tornado_marker.", text)

    def test_different_run_settings_are_not_mixed(self):
        loaded = {"new": (CONFIG, many(1), [], []), "dev": ({**CONFIG, "sails": False}, many(1), [], [])}
        with self.assertRaises(ValueError):
            stratify.build(loaded, {m: [] for m in PROVENANCE["manifests"]}, PROVENANCE, {}, 10)


class MissingTruth(unittest.TestCase):
    def test_each_kind_of_missing_truth_is_counted(self):
        a, b, c = many(3)
        a.update(survey_error="HTTP 400", tornado_reports_unscanned=2, dual_pol_volumes=0, scanned=a["scanned"][:2])
        b.update(truths={}, rows=[], sounding=None, hrrr_hours=[1, 2])
        c["truths"]["s0"] = truth(5, None, "tornado_survey")
        rep = report({"new": [a, b, c]}, {"dev": ["KZZZ 2019-01-01 00:00"], "early": [], "new": ["x"] * 4})
        m = rep["coverage"]["new"]["missing"]
        self.assertEqual(m["survey_query_failed"], [a["requested"]])
        self.assertEqual(m["no_dual_pol"], [a["requested"]])
        self.assertEqual(m["no_sounding"], [b["requested"]])
        self.assertEqual([m[k] for k in ("windows_scored", "no_tornado_truth", "tornado_reports_but_no_survey",
                                         "tornado_reports_in_scan_gaps", "truths_without_range",
                                         "fewer_volumes_decoded_than_asked", "storm_type_unlabelled")],
                         [3, 1, 1, 2, 1, 1, 3])
        self.assertEqual(m["hrrr_hours"], [1, 2])
        self.assertEqual(pick(rep, by="distance", stratum="unknown")["truths"], 1)
        self.assertEqual((rep["coverage"]["dev"]["run"], rep["coverage"]["dev"]["not_run"]), (False, 1))

    def test_loading_reports_left_out_and_absent_windows_and_drops_copied_rows(self):
        w = window("KAAA 2020-05-01 20:00", truths={"r0": truth(5, 9)})
        del w["rows"]
        twin = {**w, "requested": "KAAA 2020-05-01 20:02"}
        failed = {**w, "requested": "KBBB 2020-05-01 20:00", "label": None, "left_out": "no volumes", "scanned": []}
        empty = {**w, "requested": "KCCC 2020-05-01 20:00", "scanned": []}
        asked = [x["requested"] for x in (w, twin, failed, empty)]
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "windows.json"), "w") as f:
                json.dump({"schema": 1, "config": CONFIG, "windows": [w, twin, failed, empty]}, f)
            with open(os.path.join(d, "candidates.csv"), "w", newline="") as f:
                out = csv.DictWriter(f, FIELDS)
                out.writeheader()
                out.writerows([{"event": w["label"], **row(5, 9, "r0")}] * 2)
            _, windows, left_out, not_run = stratify.load_export(d, asked + ["KDDD 2020-05-01 20:00"])
            with self.assertRaises(ValueError):
                stratify.load_export(d, asked[1:])
        self.assertEqual([len(x["rows"]) for x in windows], [1, 1])
        self.assertEqual(left_out, [(failed["requested"], "no volumes"), (empty["requested"], "no volume decoded")])
        self.assertEqual(not_run, ["KDDD 2020-05-01 20:00"])


class Determinism(unittest.TestCase):
    def test_same_bytes_in_any_input_order(self):
        rng = random.Random(3)
        ws = many(12)
        for i, w in enumerate(ws):
            w["rows"] += [row(5 * (i % 5), 10 * i, "", str(9 + j)) for j in range(i % 4)]
        dev = [{**w, "requested": w["requested"].replace("KAAA", "KBBB")} for w in copy.deepcopy(ws)]
        types = {ws[2]["requested"]: "line"}
        manifests = {"dev": [w["requested"] for w in dev], "early": [], "new": [w["requested"] for w in ws]}
        first = report({"new": ws, "dev": dev}, manifests, types)
        for w in ws:
            rng.shuffle(w["rows"])
        rng.shuffle(ws)
        second = report({"dev": dev, "new": ws}, manifests, types)
        self.assertEqual(stratify.to_json(first), stratify.to_json(second))
        self.assertEqual(stratify.to_markdown(first), stratify.to_markdown(second))

    def test_the_bootstrap_stream_is_pinned(self):
        self.assertEqual(stratify.resamples(4, "pin", 3), PINNED)


PINNED = [[0, 1, 1, 2], [1, 1, 2, 0], [0, 1, 2, 1]]


class Corpus(unittest.TestCase):
    """The shipped provenance and labels against the repository as it stands."""

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(stratify.HERE, "provenance.json"), encoding="utf-8") as f:
            cls.provenance = json.load(f)
        cls.manifests = stratify.corpus_manifests(cls.provenance)

    def test_every_rule_still_has_the_value_its_provenance_describes(self):
        for name, rule in self.provenance["rules"].items():
            with open(os.path.join(stratify.REPO, rule["file"]), encoding="utf-8") as f:
                self.assertIn(rule["text"], f.read(), f"{name} changed: record what its new value was chosen on")

    def test_the_shipped_markers_have_no_held_out_manifest_and_the_original_does(self):
        consulted = lambda d: stratify.consulted_manifests(self.provenance, d)
        self.assertEqual(consulted("tornado_marker"), set(self.manifests))
        self.assertEqual(consulted("tornado_id"), {"events", "leadtime"})
        self.assertEqual(consulted("tornado_fusion"), {"events", "leadtime", "sample-2023"})

    def test_labels_name_real_windows(self):
        windows = {w for ws in self.manifests.values() for w in ws}
        types = stratify.load_storm_types(os.path.join(stratify.HERE, "storm_types.csv"))
        self.assertEqual(set(types) - windows, set())
        self.assertEqual(set(types.values()), {"supercell", "line", "tropical", "mixed", "stratiform", "no_storm"})


if __name__ == "__main__":
    unittest.main()

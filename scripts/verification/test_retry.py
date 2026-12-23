"""python3 -m unittest discover -s scripts/verification"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import retry  # noqa: E402


def window(requested, label=None, left_out=None, scanned=2, listed=2, sounding="X", hrrr=(1, 1)):
    return {"requested": requested, "label": label or requested, "left_out": left_out,
            "scanned": list(range(scanned)), "volumes_listed": listed, "sounding": sounding,
            "hrrr_hours": list(hrrr), "survey_error": None}


def doc(*windows, config="c"):
    return {"schema": 1, "config": config, "windows": list(windows)}


def row(event, v):
    return {"event": event, "v": v}


A, B, C = "KAAA 2019-05-01 00:00", "KBBB 2019-05-01 00:00", "KBBB 2019-05-01 00:02"


class Retry(unittest.TestCase):
    def test_picks_failed_downloads_but_not_archive_gaps(self):
        self.assertFalse(retry.damaged(window(A)))
        self.assertTrue(retry.damaged(window(A, left_out="error sending request")))
        self.assertFalse(retry.damaged(window(A, left_out="no volumes for KAAA")))
        self.assertTrue(retry.damaged(window(A, scanned=1)))
        self.assertTrue(retry.damaged(window(A, sounding=None)))
        self.assertTrue(retry.damaged(window(A, hrrr=(0, 1))))
        self.assertFalse(retry.damaged(window("KAAA 2013-05-01 00:00", hrrr=(0, 1))))

    def test_replaces_only_the_improved_window(self):
        old = doc(window(A, sounding=None), window(B, sounding=None))
        new = doc(window(A), window(B, sounding=None))
        out, rows = retry.splice(old, [row(A, 1), row(B, 1)], new, [row(A, 2), row(B, 2)])
        self.assertEqual(rows, [row(B, 1), row(A, 2)])
        self.assertEqual(out["retried"], [A])

    def test_a_rerun_that_lost_an_input_is_refused(self):
        out, rows = retry.splice(doc(window(A, sounding=None)), [row(A, 1)],
                                 doc(window(A, scanned=1)), [row(A, 2)])
        self.assertEqual((rows, out["retried"]), ([row(A, 1)], []))

    def test_windows_sharing_a_label_move_together(self):
        old = doc(window(B, sounding=None), window(C, label=B, sounding=None))
        half, rows = retry.splice(old, [row(B, 1)], doc(window(B)), [row(B, 2)])
        self.assertEqual((rows, half["retried"]), ([row(B, 1)], []))
        both, rows = retry.splice(old, [row(B, 1)], doc(window(B), window(C, label=B)), [row(B, 2)])
        self.assertEqual((rows, both["retried"]), ([row(B, 2)], [B, C]))

    def test_a_recovered_window_does_not_duplicate_rows_it_now_shares(self):
        old = doc(window(B), window(C, left_out="error"))
        out, rows = retry.splice(old, [row(B, 1)], doc(window(C, label=B)), [row(B, 1)])
        self.assertEqual((rows, out["retried"]), ([row(B, 1)], [C]))

    def test_other_settings_are_refused(self):
        with self.assertRaises(ValueError):
            retry.splice(doc(window(A)), [], doc(window(A), config="d"), [])


if __name__ == "__main__":
    unittest.main()

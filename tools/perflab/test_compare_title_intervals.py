"""Synthetic parser tests: no recorded telemetry or user data."""
import unittest
from compare_title_intervals import MARKER, batches, diff, metrics, route, timestamp


def line(seq, end, data):
    return f"INFO test: {MARKER} end_seq={seq} end_unix_us={end} values_us=" + ",".join(map(str, data))


class TestTitleIntervals(unittest.TestCase):
    def test_exact_quantiles(self):
        m = metrics([10_000] * 190 + [80_000] * 8 + [100_000, 300_000])
        self.assertEqual((m["p95_ms"], m["p99_ms"], m["worst_ms"]), (10, 80, 300))
        self.assertEqual((m["one_percent_low_fps"], m["hitches_at_least_100ms"]), (5, 2))

    def test_whole_frames_at_markers(self):
        chunks = [line(100, 1_000_000, [10_000] * 100), line(200, 3_000_000, [20_000] * 100),
                  line(300, 9_000_000, [60_000] * 100)]
        m = route(chunks, 500_000, 3_601_000)
        self.assertEqual((m["title_intervals"], m["p99_ms"], m["covered_seconds"]), (160, 60, 3.1))

    def test_sequence_discontinuity(self):
        for bad_seq in (2, 4):
            with self.assertRaisesRegex(ValueError, "lost, duplicate"):
                batches([line(2, 20, [8, 12]), line(bad_seq, 35, [15])])

    def test_clock_truncation_vs_gap(self):
        self.assertEqual(len(batches([line(2, 20, [8, 12]), line(4, 36, [7, 8])])), 2)
        with self.assertRaisesRegex(ValueError, "clock discontinuity"):
            batches([line(2, 20, [8, 12]), line(4, 40, [7, 8])])

    def test_incomplete_route(self):
        rows = [line(100, 1_000_000, [10_000] * 100)]
        for a, b in [(-1, 900_000), (0, 1_000_001)]:
            with self.assertRaisesRegex(ValueError, "not bracketed"):
                route(rows, a, b)

    def test_boundary_hitch_coverage(self):
        with self.assertRaisesRegex(ValueError, "less than 98%"):
            route([line(301, 13_000_000, [10_000] * 300 + [10_000_000])], 0, 12_000_000)

    def test_no_substitute_for_raw_data(self):
        with self.assertRaisesRegex(ValueError, "no raw title intervals"):
            batches(["generated 30 FPS", "hitch: frame interval exceeded threshold dt_ms=100"])

    def test_comparison_rejects_settings_and_duration_drift(self):
        a = {"requested_seconds": 60}
        with self.assertRaisesRegex(ValueError, "settings hashes differ"):
            diff(a, a, "A", "B")
        with self.assertRaisesRegex(ValueError, "more than 2 seconds"):
            diff(a, {"requested_seconds": 63}, "A", "A")

    def test_signed_impact(self):
        a = dict(metrics([20_000] * 199 + [200_000]), requested_seconds=60)
        b = dict(metrics([20_000] * 199 + [80_000]), requested_seconds=60)
        d = diff(a, b, "A", "A")["candidate_minus_control"]
        self.assertGreater(d["one_percent_low_fps"], 0)
        self.assertEqual(d["worst_ms"], -120)

    def test_timestamp_precision(self):
        self.assertEqual(timestamp("2031-04-05T20:06:01.123457+02:00"),
                         timestamp("2031-04-05T18:06:01.123457Z"))
        with self.assertRaisesRegex(ValueError, "explicit offset"):
            timestamp("2031-04-05T20:06:01")

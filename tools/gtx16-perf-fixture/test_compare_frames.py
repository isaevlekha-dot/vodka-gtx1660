import csv
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, main
from compare_frames import load, summary


class RawFrames(TestCase):
    def test_ties_outliers_and_nonaveraged_fps(self):
        s = summary([10.] * 99 + [1000.])
        self.assertEqual(s["p99_ms"], 10)
        self.assertEqual(s["low1_fps"], 1)
        self.assertAlmostEqual(s["mean_fps"], 100000 / 1990)
        self.assertEqual(s["over33.33_pct"], 1)

    def test_bad_inputs_and_mixed_captures_not_silently_counted(self):
        for a in [[10.] * 99, [10.] * 99 + [float('nan')], [0.] * 100, [-1.] * 100]:
            with self.assertRaises(ValueError): summary(a)
        with TemporaryDirectory() as tmp:
            p = Path(tmp) / 'mixed.csv'
            with p.open('w', newline='') as f:
                w=csv.writer(f); w.writerow(['ProcessID','frame_ms'])
                w.writerows([[1,10]] * 100 + [[2,11]])
            with self.assertRaises(ValueError): load(p,'frame_ms')
            with self.assertRaises(ValueError): load(p,'missing')


if __name__ == '__main__': main()

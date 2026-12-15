"""Synthetic parser tests: no recorded telemetry or user data."""
import unittest
from summarize_hitches import read_log, read_health, summarize, timestamp

T = "2031-04-05T12:00:"
LINES = [
    T + "01Z  INFO test: FidelityFX loader nowhere",
    T + "08Z  INFO test: times between presents over 70 frames: shortest 8.0 ms, median 35.0, 95th percentile 88.0, 99th 250.0, longest 400.0; change from one to the next: median 1.0 ms, 95th percentile 10.0, largest 300.0; total interval 5000000 us",
    T + "07Z  WARN test: hitch: frame interval exceeded threshold dt_ms=400.0 pso_wait_ms=240.1 gpu_wait_ms=250.0 prep_ms=135.0 draws=2222 making=210 copies_mb=22.5",
    T + "09Z  WARN test: hitch: frame interval exceeded threshold dt_ms=145.0 dlssfg_ms=84.0 draws=4 making=0",
    T + "09Z  WARN test: audio DSP: mixer waited for a free convolution slot",
]

class HitchSummary(unittest.TestCase):
    def test_stats_overlap_and_sample(self):
        h,w,m = read_log(LINES)
        rows = read_health(["utc,system_page_reads_s,game_gpu_shared_mib\n", T+"07.4Z,11,1560\n"])
        report = summarize(h,w,m,rows,min_draws=1000)
        self.assertEqual(report["matching_hitches"],1)
        item = report["worst_hitches"][0]
        self.assertEqual(item["frame_interval_ms"],400)
        self.assertGreater(sum(item["largest_recorded_overlapping_timings_ms"].values()),400)
        self.assertEqual(item["nearby_health"]["system_page_reads_s"],11)
        self.assertEqual(report["intervals"]["mean_title_fps_from_intervals"],14)
        self.assertEqual(report["log_markers_in_scope"]["fsr_generated_and_presented_report"],0)

    def test_window_requires_entire_interval_inside_scope(self):
        h,w,m=read_log(LINES)
        result=summarize(h,w,m,start=timestamp(T+"05Z"),end=timestamp(T+"10Z"))
        self.assertIsNone(result["intervals"])
        self.assertEqual(result["matching_hitches"],2)
        self.assertEqual(result["log_markers_in_scope"]["fidelityfx_loader_report"],0)
        self.assertEqual(result["log_markers_in_scope"]["dsp_queue_wait"],1)

    def test_no_false_correlation_when_health_is_old(self):
        h,w,m=read_log(LINES)
        rows=read_health(["utc,system_page_reads_s\n", T+"01Z,42\n"])
        self.assertIsNone(summarize(h,w,m,rows)["worst_hitches"][0]["nearby_health"])

    def test_malformed_hitch_and_none_data(self):
        h,w,m=read_log([T+"01Z  WARN test: hitch: frame interval exceeded threshold dt_ms=bad"])
        result=summarize(h,w,m)
        self.assertEqual(result["matching_hitches"],0)
        self.assertIsNone(result["intervals"])

if __name__=="__main__":
    unittest.main()

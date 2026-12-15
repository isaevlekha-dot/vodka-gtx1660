"""Generated parser fixtures. These are not recorded game or machine data."""
import unittest

from audit_stream_episode import bands, parse
from summarize_hitches import timestamp


T = "2031-04-05T10:15:"
MANUAL = T + "01Z INFO larp_gpu::cardmem: card memory: streamed textures 2 levels below the title's choice"
EVENT = T + (
    "09Z INFO larp_gpu::cardmem: streaming pressure: far streamed textures thinned to level 3 of 4 "
    "level=3 pool_mb=1750 budget_mb=2400 refused=0 shortage=0 card_over=true card_over_budget=true"
)
CARD = T + (
    "12Z INFO larp_gpu::cardmem: card memory summary pools=Geometry 705, Streamed 500, "
    "card_mb=3200 budget_mb=3100 target_mb=2940 budget_samples=100 "
    "over_target_samples=81 at_budget_samples=64 window_refused=0"
)
HITCH = T + (
    "08Z WARN larp_gpu::host: hitch: frame interval exceeded threshold "
    "dt_ms=120.0 dlssfg_ms=2.0 prep_ms=11.0 thin_wait_ms=50.0 draws=1776 making=0"
)


class StreamAudit(unittest.TestCase):
    def test_manual_two_saturates_all_adaptive_levels(self):
        self.assertEqual([bands(2, level) for level in range(5)], [[0, 0, 0, 1]] * 5)
        self.assertNotEqual(bands(0, 0), bands(0, 4))

    def test_unknown_setting_not_inferred(self):
        result = parse([EVENT])
        self.assertIsNone(result["observed_pressure_changes"][0]["effective_bands_changed"])

    def test_budgets_are_distinct_and_an_earlier_user_setting_remains_in_scope(self):
        result = parse([MANUAL, HITCH, EVENT, CARD], start=timestamp(T + "07Z"))
        event = result["observed_pressure_changes"][0]
        self.assertFalse(event["effective_bands_changed"])
        self.assertEqual(event["title_pool_budget_mb"], 2400)
        self.assertEqual(event["adjacent_card_summary_end_times"][0]["dxgi_budget_mb"], 3100)
        self.assertEqual(event["world_hitches_within_2_seconds"], 1)
        self.assertEqual(result["card_summary_windows_under_pressure"][0]["pools_mb"]["Streamed"], 500)

    def test_menu_spike_not_counted_as_world(self):
        result = parse([HITCH.replace("draws=1776", "draws=40")])
        self.assertEqual(result["world_hitches_ge_100ms"], 0)
        self.assertEqual(result["observed_pressure_changes"], [])


if __name__ == "__main__":
    unittest.main()

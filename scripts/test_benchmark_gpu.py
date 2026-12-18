"""Hardware-free checks for the GPU comparison contract."""
import unittest

from benchmark_gpu import summarize
from benchmark_media import skipped_slots


class Comparison(unittest.TestCase):
    def test_missing_frame_slots_come_from_rtp_not_receive_jitter(self):
        self.assertEqual(skipped_slots([1500, 3000, 4500]), 0)
        self.assertEqual(skipped_slots([1500, 6000, 9000]), 3)
        for stamps in ([1500, 1500], [3000, 1500], [1500, 3001]):
            with self.assertRaises(ValueError):
                skipped_slots(stamps)

    def test_summary_requires_both_modes_and_takes_median_of_per_run_percentiles(self):
        trial = dict(duty=90, gpu_pct=84, graphics_mhz=2100, encoder_pct=10, fps=60,
                     encoder_p50_ms=4, encoder_p95_ms=5, encoder_p99_ms=7,
                     render_to_encoded_p95_ms=6, frame_gap_p95_ms=17, wire_mbps=18,
                     working_set_mib=76, cpu_one_core_pct=4, skipped_slots=1,
                     received_frames=599, over_budget=0, overlap_frames=0, peak_temp_c=55)
        rows = [dict(trial, backend=backend, iteration=i, encoder_p95_ms=4 * i)
                for i in (1, 2) for backend in ("direct", "direct-async")]
        with self.assertRaises(ValueError):
            summarize(rows[:-1], [90], 2)
        with self.assertRaises(ValueError):
            summarize(rows[:2] * 2, [90], 2)
        sync, asynchronous = summarize(rows, [90], 2)
        self.assertEqual(sync["encoder_p95_ms"], 6)
        self.assertEqual(asynchronous["skipped_slots"], 2)
        self.assertEqual(asynchronous["gpu_pct"], 84)


if __name__ == "__main__":
    unittest.main()

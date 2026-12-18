import unittest
from unittest.mock import Mock, patch

from run_latency import surface_layers
from stream_compare import NAME, TV, frame_gaps, read_marker, sample_bounds, summarize


class Comparison(unittest.TestCase):
    def test_marker_rejects_blank_occluded_and_corrupt(self):
        value = 1234
        bits = 0xA5 | (value << 8) | ((value ^ 65535) << 24)
        pixels = [229 if bits >> i & 1 else 22 for i in range(40)]
        self.assertEqual(read_marker(pixels), value)
        for i in range(40):
            bad = pixels.copy()
            bad[i] = 255 - bad[i]
            self.assertIsNone(read_marker(bad))
        self.assertIsNone(read_marker([0] * 40))
        self.assertIsNone(read_marker([125] * 40))

    def test_sampling_cost_is_reported_as_a_range(self):
        self.assertEqual(sample_bounds(10_000_000, 55_000_000, 78_000_000), [45, 68])
        self.assertEqual(sample_bounds(55_000_000, 50_000_000, 62_000_000), [0, 7])
        self.assertIsNone(sample_bounds(90, 20, 80))

    def test_fences_are_unique_and_gaps_are_not_synthetic_frames(self):
        times = [1, 1, 16_000_001, 50_000_001]
        self.assertEqual(frame_gaps(times), [16, 34])

    def test_uses_only_selected_clients_video_surface(self):
        moon = "SurfaceView[com.limelight/com.limelight.Game](BLAST)#29"
        sofa = "SurfaceView[dev.livingroom.streamlab/.MainActivity](BLAST)#30"
        layers = [moon, sofa, "Background for " + moon]
        self.assertEqual(surface_layers(layers), {sofa})
        self.assertEqual(surface_layers(layers, "com.limelight"), {moon})

    def test_held_frames_age_and_silent_time_counts_against_rate(self):
        timeline = "source 2560 1440 10000000\n1 10000\n2 170000\n"
        result = summarize(
            timeline,
            [1, 1, 16000001, 50000001],
            [(2, 370000, 420000), (2, 970000, 1030000)],
            0.1,
        )
        self.assertEqual(result["fps"], 30)
        self.assertEqual(result["age_p95_ms"], [80, 86])
        self.assertEqual(result["over_25_ms"], 1)
        self.assertEqual(result["probe_p95_ms"], 6)

    def test_missing_or_future_markers_invalidate_trial(self):
        for marker in (None, 3, 2):
            with self.assertRaisesRegex(RuntimeError, "verified source markers"):
                summarize(
                    "source 2560 1440 10000000\n1 10000\n2 170000\n",
                    [1, 2],
                    [(marker, 11000, 12000)],
                    1,
                )

    @patch("stream_compare.time.sleep")
    @patch("stream_compare.api")
    def test_pair_waits_for_single_local_request(self, api, _sleep):
        tv = TV("unused", "emulator-5580")
        tv.tap = Mock()
        tv.ui = Mock(side_effect=[[{"text": NAME}], [{"text": "Pair 0123"}]])
        api.side_effect = [
            {"pairings": []},
            {"pairings": [{"address": "127.0.0.1", "id": "local"}]},
            {"status": True},
        ]
        tv.pair(None, "test")
        self.assertEqual(
            api.call_args.args[-1], {"pin": "0123", "pairing_id": "local", "name": NAME}
        )

    @patch("stream_compare.time.sleep")
    @patch("stream_compare.api")
    def test_pair_never_submits_to_unexpected_peer(self, api, _sleep):
        for peers in ([{"address": "192.0.2.1"}], [{"address": "127.0.0.1"}] * 2):
            tv = TV("unused", "emulator-5580")
            tv.tap = Mock()
            tv.ui = Mock(side_effect=[[{"text": NAME}], [{"text": "Pair 0123"}]])
            api.reset_mock()
            api.return_value = {"pairings": peers}
            with self.assertRaisesRegex(RuntimeError, "Unexpected pairing peer"):
                tv.pair(None, "test")
            api.assert_called_once_with(None, "test", "pin")

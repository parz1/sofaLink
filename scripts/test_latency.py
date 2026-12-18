import unittest
from run_latency import surface_layers, PROFILES
from analyze_latency import presentation_counts, coverage_issues, summarize_audio, validate_audio_mode, identify_profile, audio_window, compare, join_frame, source_counts


class Latency(unittest.TestCase):
    def test_shifted_rtp_uses_source_ids_for_decode_stalls(self):
        from analyze_latency import decoder_gaps
        outputs = {90000: [0, 0, 0], 91482: [0, 0, 110_000_000], 94482: [0, 0, 250_000_000]}
        gaps = decoder_gaps(outputs, {91482}, 1500, {90000: 60, 91482: 61, 94482: 63})
        self.assertEqual(gaps["idr_stalls"], 1)
        self.assertEqual(gaps["non_idr_stalls"], 0)


    def test_half_rate_is_distinct_from_slow_decode_or_30fps_source(self):
        from analyze_latency import cadence
        def samples(rate, decode):
            return [dict(observedClientNs=i * 250_000_000, vsyncCount=i * rate // 4,
                         decodedOutputs=i * decode // 4, displayRefreshHz=60, refreshRetries=int(i > 5))
                    for i in range(9)]
        self.assertEqual(cadence(samples(30, 60), 60)["half_rate_seconds"], 2)
        self.assertEqual(cadence(samples(30, 60), 60)["refresh_retries"], 1)
        for rate, decode, fps in [(60, 60, 60), (30, 30, 60), (30, 60, 30)]:
            self.assertEqual(cadence(samples(rate, decode), fps)["half_rate_seconds"], 0)
        self.assertIsNone(cadence([], 60)["half_rate_seconds"])

    def test_audio_phase_distinguishes_fallback_from_valid_tv_guidance(self):
        from analyze_latency import audio_phase_samples
        tv = [dict(audioPhase=True)]
        phase = {1: dict(active=True, audio_delay_ns=82_000_000),
                 2: dict(active=True, audio_delay_ns=None),
                 3: dict(active=False, audio_delay_ns=85_000_000)}
        self.assertEqual(audio_phase_samples("audio", tv, phase), [82.0])
        self.assertEqual(audio_phase_samples("fixed", [{}], {1: dict(active=True)}), [])
        with self.assertRaises(ValueError):
            audio_phase_samples("fixed", tv, phase)
        with self.assertRaises(ValueError):
            audio_phase_samples("audio", tv, {1: dict(active=True, audio_delay_ns=81_000_000)})

    def test_coordinated_requires_host_phase_evidence(self):
        from analyze_latency import phase_samples
        with self.assertRaises(ValueError):
            phase_samples("coordinated", {}, [], [90000])
        cfg = {"phase_request_delay_ns": 82_000_000}
        with self.assertRaises(ValueError):
            phase_samples("interactive", cfg, [], [90000])
        event = dict(type="frame_phase", rtp=90000, source_id=60, deadline_ns=1_100_000_000,
                     active=True, shift_ns=0)
        self.assertEqual(phase_samples("coordinated", cfg, [event], [90000])[90000], event)
        revised = {"phase_request_delay_ns": 85_000_000}
        self.assertEqual(phase_samples("coordinated", revised, [event], [90000])[90000], event)
        with self.assertRaises(ValueError):
            phase_samples("coordinated", cfg, [event], [90000, 91500])
        packed = {"type": "host_frames", "rows": [[90000, 1, 2, 3, 4]], "phase": event}
        self.assertEqual(phase_samples("coordinated", revised, [packed], [90000])[90000], event)

    def test_coordinated_distinguishes_old_receivers_and_rejects_missing_limit(self):
        from analyze_latency import phase_bridge
        tv = [{"audioPlayedFrames": 1, "phaseBridgeLimit": 3}]
        self.assertEqual(phase_bridge("coordinated", tv, "3"), 3)
        self.assertIsNone(phase_bridge("coordinated", [{}], None))
        with self.assertRaises(ValueError):
            phase_bridge("coordinated", [{}], "3")
        with self.assertRaises(ValueError):
            phase_bridge("interactive", tv, None)

    def test_interactive_checks_real_clock_threshold_and_output(self):
        m = dict(audioPlayedFrames=1, audioVideoSyncEnabled=True, audioBackend="AudioTrack",
                 audioSelection="audiotrack-interactive", audioOutputBufferFrames=2880,
                 presentationMode="interactive", audioRatePpm=0, audioTargetReserveMs=96,
                 playoutRevision=2, audioStartThresholdFrames=2880)
        validate_audio_mode("interactive", [m])
        startup = dict(m, playoutRevision=6, audioRatePpm=10000, observedClientNs=1)
        with self.assertRaises(ValueError):
            validate_audio_mode("coordinated", [startup, dict(startup, observedClientNs=5_000_000_000)])
        validate_audio_mode("coordinated", [startup])
        current = dict(startup, playoutRevision=10)
        validate_audio_mode("coordinated", [current])
        smooth = dict(current, playoutRevision=11, audioRatePpm=18750,
                      audioPeakRatePpm=19000, audioRateChanges=32, audioDiscardedFrames=0)
        validate_audio_mode("coordinated", [smooth, dict(smooth, observedClientNs=5_000_000_000, audioRatePpm=500)])
        with self.assertRaises(ValueError):
            validate_audio_mode("coordinated", [smooth, dict(smooth, playoutRevision=12)])
        for invalid in (dict(smooth, audioRatePpm=18751), dict(smooth, audioPeakRatePpm=26000),
                        dict(smooth, audioRatePpm=-2750)):
            with self.assertRaises(ValueError):
                validate_audio_mode("coordinated", [invalid])
        with self.assertRaises(ValueError):
            validate_audio_mode("coordinated", [smooth, dict(smooth, observedClientNs=5_000_000_000)])
        with self.assertRaises(ValueError):
            validate_audio_mode("coordinated", [startup, current])
        for bad in (dict(startup, audioRatePpm=15000), dict(startup, playoutRevision=5)):
            with self.assertRaises(ValueError):
                validate_audio_mode("coordinated", [bad])
        with self.assertRaises(ValueError):
            validate_audio_mode("interactive", [startup])
        refill = dict(m, audioRatePpm=-2500, playoutRevision=3, audioTargetReserveMs=99)
        validate_audio_mode("interactive", [refill])
        validate_audio_mode("interactive", [dict(refill, playoutRevision=4)])
        validate_audio_mode("interactive", [dict(refill, playoutRevision=5, audioTargetReserveMs=96)])
        with self.assertRaises(ValueError):
            validate_audio_mode("interactive", [refill, dict(refill, playoutRevision=4)])
        with self.assertRaises(ValueError):
            validate_audio_mode("interactive", [m, refill])
        for changed in (dict(audioStartThresholdFrames=0), dict(audioVideoSyncEnabled=False),
                        dict(audioRatePpm=8000), dict(audioBackend="AAudio")):
            with self.assertRaises(ValueError):
                validate_audio_mode("interactive", [m | changed])

    def test_recovery_probe_only_drops_one_predicted_slice_after_warmup(self):
        from check_decoder_recovery import relay
        from io import BytesIO
        from unittest.mock import Mock

        def record(stamp, nal):
            payload = bytes([128, 224, 0, stamp]) + stamp.to_bytes(4, "big") + bytes(4) + bytes([nal << 1, 1, 1])
            return len(payload).to_bytes(2, "big") + payload

        warmup = b"".join(record(i, 1) for i in range(90))
        key = record(90, 19)
        tail = record(92, 1)
        stream = BytesIO(warmup + key + record(91, 1) + tail)
        tv = Mock()
        self.assertEqual(relay(stream, tv), 91)
        self.assertEqual(b"".join(c.args[0] for c in tv.sendall.call_args_list), warmup + key + tail)
        with self.assertRaises(ValueError):
            relay(BytesIO(key[:-1]), tv)

    def test_continuity_includes_the_gap_across_window_boundaries(self):
        from analyze_latency import continuity
        events = [dict(type="host_frames", rows=[[0, 0], [1, 14_900_000_000],
                                                [2, 15_200_000_000], [3, 15_216_000_000]])]
        metrics = continuity(events, 5, 25, [90_000_000, 90_000_000, 141_000_000])
        self.assertEqual(metrics["draw"], dict(max_ms=300, over_50_ms=1))
        self.assertEqual(metrics["present"], dict(max_ms=51, over_50_ms=1))

    def test_surface_sample_without_request_match_is_still_a_presentation(self):
        from analyze_latency import continuity
        result = continuity([{"type": "configuration"}], 5, 15, [100_000_000, 160_000_000],
                            [1, 100_000_000, 130_000_000, 160_000_000, 300_000_000])
        self.assertEqual(result["present"]["over_50_ms"], 1)
        self.assertEqual(result["surface"], dict(max_ms=30, over_50_ms=0))

    def test_sender_acceptance_requires_the_requested_window_and_complete_ordered_output(self):
        from analyze_latency import validate_sender
        events = [dict(type="configuration", send_window=2),
                  dict(type="host_frames", rows=[[90, 1]]),
                  dict(type="host_stopped", sender=dict(completed=1, peak=2, errors=0))]
        validate_sender(events, 2)
        with self.assertRaises(ValueError):
            validate_sender(events, 1)
        for field, value in (("peak", 3), ("completed", 2), ("errors", 1)):
            with self.assertRaises(ValueError):
                validate_sender(events[:-1] + [dict(events[-1], sender=dict(events[-1]["sender"], **{field: value}))], 2)
        validate_sender([dict(type="configuration")], None)

    def test_log_control_rejects_partial_drain_wrong_mode_and_drops(self):
        from analyze_latency import validate_log
        events = [dict(type="configuration", log_mode="background"),
                  dict(type="host_stopped", trace_drops=0,
                       log_stats=dict(written_before_stop=1))]
        validate_log(events, "background")
        with self.assertRaises(ValueError):
            validate_log(events, "inline")
        with self.assertRaises(ValueError):
            validate_log([events[0], dict(type="client"), events[1]], "background")
        with self.assertRaises(ValueError):
            validate_log([events[0], dict(events[1], trace_drops=1)], "background")
        validate_log([dict(type="configuration"), dict(type="host_stopped")], None)

    def test_draw_gap_uses_host_frames_even_if_no_client_output(self):
        from analyze_latency import max_draw_gap_ms
        hosts = {1: [1, 45_127_448_700], 3: [3, 45_484_031_200], 2: [2, 45_471_380_400]}
        self.assertEqual(max_draw_gap_ms(hosts), 343.932)
        self.assertIsNone(max_draw_gap_ms({1: hosts[1]}))

    def test_store_isolation_rejects_restart_and_missing_guest_samples(self):
        from analyze_latency import validate_store_trace
        data = "Tasks: 123 total\n 123  42.0 dev.livingroom.streamlab\n" * 50
        validate_store_trace(data, 50)
        for bad in ("", data[:40], data + " 123  1.5 com.android.vending:background\n"):
            with self.assertRaises(ValueError):
                validate_store_trace(bad, 50)

    def test_loss_recovery_first_output_requires_uncached_header_idr(self):
        from check_decoder_recovery import verify_restart
        row = [112] + [0]*14
        events = [dict(type="hevc_idr", rtp=112, vps=True),
                  dict(type="client_frames", trace=dict(outputs=[[90], row]))]
        verify_restart(events, 100)
        row[14] = 1
        with self.assertRaises(RuntimeError):
            verify_restart(events, 100)
        row[14] = 0
        events[0]["vps"] = False
        with self.assertRaises(RuntimeError):
            verify_restart(events, 100)

    def test_decoder_mode_matches_active_client_and_legacy_capture(self):
        from analyze_latency import validate_decoder_mode
        validate_decoder_mode("poll", [{}])
        validate_decoder_mode("adaptive", [{"decoderMode": "adaptive"}])
        with self.assertRaises(ValueError):
            validate_decoder_mode("adaptive", [{"decoderMode": "async"}])
        validate_decoder_mode("deadline", [{"decoderMode": "deadline"}])
        for frames in ([{}], [{"decoderMode": "async"}],
                       [{"decoderMode": "deadline"}, {"decoderMode": "poll"}]):
            with self.assertRaises(ValueError):
                validate_decoder_mode("deadline", frames)

    def test_missed_budget_partitions_matched_frames_using_the_same_audio_target(self):
        from analyze_latency import explain_budget
        def sample(present, decode, target):
            return dict(render_to_compositor_ms=present, render_to_decoded_ms=decode,
                        render_to_audio_target_ms=target)
        frames = [sample(70, 40, 84), sample(71, 70.5, 90), sample(78, 45, 96),
                  sample(82, 69, 80), sample(83, 20, 93), sample(97, 37, 85),
                  sample(None, 35, 90), sample(71, 40, None)]
        counts = explain_budget(frames, 70, 60)
        self.assertEqual(counts, dict(matched=6, within=1, decoded_late=1, audio_too_late=1,
                                      no_suitable_slot=2, earlier_slot_possible=1))
        self.assertIsNone(explain_budget(frames, 70, 0))
        self.assertIsNone(explain_budget(frames, None, 60))

    def test_coordinated_budget_requires_free_request_and_audio_headroom(self):
        from analyze_latency import explain_budget
        frame = dict(rtp=2, render_to_compositor_ms=81.355, render_to_decoded_ms=28.092,
                     render_to_audio_target_ms=88.841, render_to_request_ms=84.697)
        requests = {1: 1_000_000_000, 2: 1_016_666_667}
        counts = explain_budget([frame], 80, 60, requests)
        self.assertEqual(counts["earlier_slot_occupied"], 1)
        self.assertEqual(counts["earlier_slot_possible"], 0)
        del requests[1]
        self.assertEqual(explain_budget([frame], 80, 60, requests)["earlier_exceeds_lead"], 1)
        frame["render_to_audio_target_ms"] = 80
        self.assertEqual(explain_budget([frame], 80, 60, requests)["earlier_slot_possible"], 1)

    def test_resampling_counts_discarded_frames_and_rejects_steady_splices(self):
        from analyze_latency import audio_window, playout_issues
        events = [dict(type="client", host_monotonic_ns=t * 10**9, metrics=dict(
            audioBackend="AudioTrack", audioPlayedFrames=4800, audioTimestampAgeMs=10,
            audioResets=0, audioUnderruns=0, audioDiscardedFrames=d))
            for t, d in [(4, 480), (6, 480), (8, 720)]]
        first = audio_window(events)
        self.assertEqual(first["startup"]["audioDiscardedFrames"], 480)
        self.assertEqual(first["audioDiscardedFrames"], 240)
        self.assertTrue(playout_issues(first, 18, require_startup=True))
        events[-1]["metrics"]["audioDiscardedFrames"] = 480
        self.assertFalse(playout_issues(audio_window(events), 18, require_startup=True))

    def test_coordinated_first_window_requires_clean_startup_and_observed_audio(self):
        from analyze_latency import playout_issues
        audio = dict(timestamped=10, audioBackend="AudioTrack", audioUnderruns=0, audioResets=0)
        self.assertTrue(playout_issues(audio, 15, require_startup=True))
        audio["startup"] = dict(audioUnderruns=1, audioResets=0, audioPlayedFrames=6000)
        self.assertTrue(playout_issues(audio, 15, require_startup=True))
        self.assertFalse(playout_issues(audio, 15))
        audio["startup"]["audioUnderruns"] = 0
        self.assertFalse(playout_issues(audio, 15, require_startup=True))
        audio["startup"]["audioPlayedFrames"] = 0
        self.assertTrue(playout_issues(audio, 15, require_startup=True))

    def test_playout_acceptance_rejects_lower_latency_at_audio_cost(self):
        from analyze_latency import playout_issues
        audio = dict(timestamped=38, audioUnderruns=0, audioResets=0, audioClockDrops=0)
        self.assertFalse(playout_issues(audio, 15))
        for counter in ("audioUnderruns", "audioResets", "audioClockDrops"):
            self.assertTrue(playout_issues(dict(audio, **{counter: 1}), 10))
        self.assertTrue(playout_issues(audio, 26))
        self.assertTrue(playout_issues(audio, None))
        self.assertTrue(playout_issues({}, 10))

    def test_latency_explanation_uses_one_measured_frame(self):
        from analyze_latency import compositor_sample
        frames = [dict(rtp=1, render_to_compositor_ms=142., render_to_decoded_ms=118.),
                  dict(rtp=2, render_to_compositor_ms=147., render_to_decoded_ms=28.),
                  dict(rtp=3, render_to_compositor_ms=None, render_to_decoded_ms=134.)]
        self.assertEqual(compositor_sample(frames, 146.75), frames[1])
        self.assertIsNone(compositor_sample(frames[2:], None))

    def test_playout_comparisons_check_actual_output_and_keep_audio_sync(self):
        metrics = dict(audioPlayedFrames=48000, audioVideoSyncEnabled=True, presentationMode="vsync",
                       audioBackend="AAudio", audioSelection="aaudio-compact", audioTargetReserveMs=10,
                       audioOutputBurstFrames=960, audioOutputBufferFrames=960)
        validate_audio_mode("compact", [metrics])
        with self.assertRaises(ValueError):
            validate_audio_mode("compact", [dict(metrics, audioSelection="aaudio")])
        with self.assertRaises(ValueError):
            validate_audio_mode("compact", [dict(metrics, audioBackend="AudioTrack")])
        with self.assertRaises(ValueError):
            validate_audio_mode("compact", [dict(metrics, audioVideoSyncEnabled=False)])
        validate_audio_mode("track", [dict(metrics, audioBackend="AudioTrack", audioSelection="audiotrack")])
        with self.assertRaises(ValueError):
            validate_audio_mode("push", [dict(metrics, audioBackend="AAudio", audioSelection="audiotrack-40")])
        validate_audio_mode("balanced", [dict(metrics, audioSelection="aaudio-30", audioOutputBufferFrames=1440)])
        with self.assertRaises(ValueError):
            validate_audio_mode("push", [dict(metrics, audioSelection="audiotrack-40", audioBackend="AudioTrack")])
        validate_audio_mode("push", [dict(metrics, audioSelection="audiotrack-40", audioBackend="AudioTrack",
                                          audioOutputBufferFrames=1920)])

    def test_playout_summary_never_pools_different_stages_or_missing_samples(self):
        from analyze_latency import summarize_playout
        runs = [dict(profile="live", compositor_fps=fps, stages=dict(
                    render_to_compositor_ms=dict(p95=p95), decode_to_target_ms=dict(p50=wait)))
                for fps, p95, wait in [(60, 114, 80), (58, 118, 75)]]
        result = summarize_playout(runs)
        self.assertEqual(result["mean_compositor_fps"], 59)
        self.assertEqual(result["render_to_compositor_p95_ms"], 116)
        self.assertEqual(result["decode_to_target_p50_ms"], 77.5)
        self.assertIsNone(result["render_to_decoded_p50_ms"])
        runs[0]["stages"].clear()
        self.assertIsNone(summarize_playout(runs)["render_to_compositor_p95_ms"])

    def test_phase_summary_exposes_the_worst_window_and_guidance_coverage(self):
        from analyze_latency import summarize_playout
        runs = [dict(profile="coordinated", compositor_fps=60, host_frames=600,
                     stages=dict(render_to_compositor_ms=dict(p95=p95),
                                 audio_phase_frames=count))
                for p95, count in [(75, 600), (81, 555)]]
        result = summarize_playout(runs)
        self.assertEqual(result["worst_compositor_p95_ms"], 81)
        self.assertEqual(result["audio_phase_frames"], 1155)
        self.assertEqual(result["min_audio_phase_pct"], 92.5)
        for run in runs:
            del run["stages"]["audio_phase_frames"]
        self.assertNotIn("audio_phase_frames", summarize_playout(runs))

    def test_compositor_budget_fails_each_slow_or_unpaired_window(self):
        from analyze_latency import budget_issues
        run = dict(expected=600, compositor_matches=590,
                   stages=dict(render_to_compositor_ms=dict(p95=80.0)))
        self.assertFalse(budget_issues(run, 80))
        self.assertTrue(budget_issues(run, 79))
        self.assertTrue(budget_issues(dict(run, compositor_matches=500), 80))
        self.assertTrue(budget_issues(dict(run, stages={}), 80))
        self.assertFalse(budget_issues(dict(run, stages={}), None))

    def test_control_summary_applies_equal_budget_without_changing_original_gate(self):
        from analyze_latency import summarize_playout
        control = dict(profile="tuned", expected=600, compositor_fps=60,
                       compositor_matches=585, acceptance_issues=[], audio_window={},
                       stages=dict(render_to_compositor_ms=dict(p95=77)),
                       budget_breakdown=dict(matched=580, within=490))
        fast = dict(control, stages=dict(render_to_compositor_ms=dict(p95=65)))
        result = summarize_playout([control, fast, dict(fast, acceptance_issues=["underrun"])], 70)
        self.assertEqual(result["passed_windows"], 2)
        self.assertEqual(result["passed_with_budget"], 1)
        self.assertEqual(result["budget_breakdown"]["matched"], 1740)
        self.assertEqual(control["acceptance_issues"], [])

    def test_fast_playout_summary_reports_every_failed_window(self):
        from analyze_latency import summarize_playout
        run = dict(profile="live", compositor_fps=60, stages=dict(render_to_compositor_ms=dict(p95=99)),
                   acceptance_issues=[], audio_window=dict(audioUnderruns=0, audioResets=0))
        slow = dict(run, compositor_fps=49, acceptance_issues=["low fps", "underrun"],
                    audio_window=dict(audioUnderruns=3, audioResets=0))
        result = summarize_playout([run, run, slow])
        self.assertEqual(result["render_to_compositor_p95_ms"], 99)
        self.assertEqual(result["passed_windows"], 2)
        self.assertEqual(result["min_compositor_fps"], 49)
        self.assertEqual(result["device_underruns"], 3)
        self.assertIsNone(result["network_drops"])

    def test_first_snapshot_after_warmup_cannot_hide_an_underrun(self):
        events = [dict(type="client", host_monotonic_ns=t * 10**9,
                       metrics=dict(audioUnderruns=n, audioResets=0, audioSilenceFrames=0))
                  for t, n in [(1, 4), (4, 7), (5, 8), (6, 8)]]
        first = audio_window(events, 5)
        self.assertEqual(first["startup"]["audioUnderruns"], 7)
        self.assertEqual(first["audioUnderruns"], 1)
        self.assertNotIn("startup", audio_window(events, 15))

    def test_audio_counters_cross_window_boundaries(self):
        events = [dict(type="client", host_monotonic_ns=t * 10**9,
                       metrics=dict(audioUnderruns=n, audioResets=0))
                  for t, n in [(4, 6), (6, 6), (14, 8), (15, 10), (18, 10)]]
        self.assertEqual(audio_window(events, 5)["audioUnderruns"], 2)
        later = audio_window(events, 15)
        self.assertEqual(later["audioUnderruns"], 2)
        self.assertEqual(later["cumulative"]["audioUnderruns"], 10)

    def test_primed_and_paced_modes_keep_the_device_audio_clock(self):
        metrics = dict(audioPlayedFrames=480, audioVideoSyncEnabled=True, presentationMode="vsync",
                       audioBackend="AudioTrack", audioSelection="audiotrack-prime", audioOutputBufferFrames=2880)
        validate_audio_mode("prime", [metrics])
        with self.assertRaises(ValueError):
            validate_audio_mode("pace", [metrics])
        validate_audio_mode("pace", [dict(metrics, presentationMode="pace")])
        validate_audio_mode("slot", [dict(metrics, presentationMode="pace", audioSelection="audiotrack-live-60")])
        validate_audio_mode("game", [dict(metrics, presentationMode="pace", audioSelection="audiotrack-game")])
        tuned = dict(metrics, presentationMode="pace", audioSelection="audiotrack-tuned", audioRatePpm=5000)
        validate_audio_mode("tuned", [tuned])
        coupled = dict(tuned, audioSelection="audiotrack-coupled", audioTargetReserveMs=84)
        validate_audio_mode("coupled", [coupled])
        revised = dict(coupled, playoutRevision=2, audioTargetReserveMs=99)
        validate_audio_mode("coupled", [revised])
        with self.assertRaises(ValueError):
            validate_audio_mode("coupled", [revised, coupled])
        with self.assertRaises(ValueError):
            validate_audio_mode("coupled", [dict(revised, audioTargetReserveMs=84)])
        for bad in [tuned, dict(coupled, audioRatePpm=7500), dict(coupled, audioTargetReserveMs=48)]:
            with self.assertRaises(ValueError):
                validate_audio_mode("coupled", [bad])
        with self.assertRaises(ValueError):
            validate_audio_mode("tuned", [dict(tuned, audioRatePpm=8000)])
        with self.assertRaises(ValueError):
            validate_audio_mode("slot", [dict(metrics, presentationMode="pace")])
        with self.assertRaises(ValueError):
            validate_audio_mode("pace", [dict(metrics, presentationMode="pace", audioVideoSyncEnabled=False)])

    def test_playout_profile_identifies_audio_path(self):
        from latency_profiles import playout_profile
        name = PROFILES["4k60-hevc-refresh"].name
        self.assertEqual(playout_profile(name, "sync"), name)
        live = playout_profile(name, "live")
        self.assertNotIn("aaudio", live)
        self.assertIn("audiotrack-live", live)
        self.assertNotEqual(live, playout_profile(name, "push"))
        self.assertIn("audiotrack-live-60", playout_profile(name, "reserve"))

    def test_live_has_no_native_ring_counters(self):
        m = dict(audioPlayedFrames=48000, audioVideoSyncEnabled=True, presentationMode="vsync",
                 audioBackend="AudioTrack", audioSelection="audiotrack-live", audioTargetReserveMs=0,
                 audioOutputBufferFrames=1920,
                 audioTimestampAgeMs=20, audioSilenceFrames=0, audioClockDrops=0, audioUnderruns=0)
        validate_audio_mode("live", [m])
        with self.assertRaises(ValueError):
            validate_audio_mode("live", [dict(m, audioSelection="audiotrack-40")])
        events = [dict(type="client", host_monotonic_ns=t * 10**9, metrics=m) for t in (5, 6)]
        window = audio_window(events)
        self.assertNotIn("audioSilenceFrames", window)
        self.assertNotIn("audioClockDrops", window)
        from analyze_latency import playout_issues
        self.assertFalse(playout_issues(dict(window, audioResets=0), 12))

    def test_idr_stalls_exclude_missing_output_and_reordered_traces(self):
        from analyze_latency import decoder_gaps
        outputs = {stamp: [stamp, 1, ms * 1_000_000] for stamp, ms in
                   [(1500, 164), (0, 10), (3000, 181), (6000, 410), (7500, 520)]}
        report = decoder_gaps(outputs, {1500, 6000}, 1500)
        self.assertEqual(report["idr_samples"], 1)
        self.assertEqual(report["idr_gap_p50_ms"], 154)
        self.assertEqual(report["idr_stalls"], 1)
        self.assertEqual(report["non_idr_stalls"], 1)

    def test_hevc_refresh_is_separate_from_repeated_headers(self):
        cfg = dict(fps=60, width=3840, height=2160, bitrate=40000, benchmark_desktop=False,
                   codec="hevc", scene_adapter=42, hevc_refresh_headers=True)
        tv = dict(videoWidth=3840, videoHeight=2160, surfaceWidth=3840, surfaceHeight=2160,
                  displayWidth=3840, displayHeight=2160, displayRefreshHz=60, rendered=1)
        self.assertNotEqual(identify_profile(cfg, [tv]), PROFILES["4k60-hevc"])
        self.assertEqual(identify_profile(cfg, [tv]), PROFILES["4k60-hevc-refresh"])
        self.assertEqual(identify_profile(dict(cfg, hevc_wide_rtp=True), [tv]).name,
                         "direct-scene-avd36-2160p60-hevc-main-40M-refresh-rtp16k-aaudio-vsync-v1")
        with self.assertRaises(ValueError):
            identify_profile(dict(cfg, hevc_refresh_headers=False, hevc_wide_rtp=True), [tv])

    def test_surface_control_counts_only_distinct_present_fences_within_window(self):
        from analyze_latency import surface_control
        start = 10_000_000_000
        sample = dict(startNs=start, endNs=start+16_000_000_000, width=3840, height=2160,
                      posts=[start+i*10_000_000 for i in range(1600)])
        rows = [[n, start + n*20_000_000, 1] for n in range(1, 800)]
        result = surface_control(sample, rows + [rows[300], [1, 0, 1]], PROFILES["4k60"], 5)
        self.assertEqual(result["compositor_fps"], 50)
        self.assertEqual(result["posted_fps"], 100)
        with self.assertRaises(ValueError):
            surface_control(sample, rows, PROFILES["1440p"], 5)

    def test_codec_pressure_includes_unrendered_frames_and_separates_input_credit(self):
        from analyze_latency import stage_timings
        rows = [[i, 15, 40, 45, 41, 0, 0, 1, 13, 6, 2, 1, 3, 4] for i in (10, 20)]
        samples = [[r[0]] + [v * 1_000_000 for v in r[1:12]] + r[12:] for r in rows]
        measured = stage_timings(samples, [], [])
        for stage, value in (("fifo_handler", 4), ("no_input", 6), ("no_credit", 2),
                             ("submit_call", 1), ("all_input_wait", 12)):
            self.assertEqual(measured[stage + "_ms"]["p95"], value)
        self.assertEqual(measured["expanded_outputs"], 2)
        self.assertEqual(stage_timings([samples[0]+[1], samples[1]+[0]], [], [])["reused_headers"], 1)
        self.assertNotIn("no_input_ms", stage_timings([r[:7] for r in rows], [], []))

    def test_refresh_timing_counts_every_header_idr_and_missing_output(self):
        from analyze_latency import refresh_timings
        events = [dict(type="hevc_idr", rtp=i, vps=i != 1) for i in range(5)]
        rows = {i: [i, 0, i * 1_000_000] + [0]*11 + [1] for i in (1, 2, 3)}
        result = refresh_timings(events, {1, 2, 3, 4}, rows)
        self.assertEqual(result["header_idrs"], 3)
        self.assertEqual(result["decoded"], 2)
        self.assertEqual(result["reused"], 2)
        self.assertEqual(result["submit_to_output_ms"]["p50"], 2.5)

    def test_deadline_counts_include_suppressed_outputs_and_exclude_clock_misses(self):
        from analyze_latency import stage_timings
        outputs = [[1, 10, 20, 22, 21, 1, 22],   # on time
                   [2, 10, 30, 22, 31, 1, 30],   # late, allowed
                   [3, 10, 50, 22, 51, 0, 0],    # late, suppressed
                   [4, 10, 20, 21, 21, 1, 0],    # immediate fallback
                   [5, 10, 20, 0, 21, 0, 0]]     # decode only
        measured = stage_timings(outputs, [], [])
        self.assertEqual(measured["clocked_outputs"], 3)
        self.assertEqual(measured["outputs_past_target"], 2)
        self.assertEqual(measured["late_suppressed"], 1)
        self.assertNotIn("clocked_outputs", stage_timings(outputs[-2:], [], []))

    def test_stage_timings_do_not_require_render_callbacks(self):
        from analyze_latency import stage_timings
        outputs = [[i, 1_000_000, 5_000_000, 0, 6_000_000, 1, i] for i in range(1, 5)]
        metrics = [dict(observedClientNs=t, vsyncCount=n) for t,n in [(1, 10), (1_000_000_001, 70)]]
        data = stage_timings(outputs, [10_000_000, 10_000_000, 43_000_000], metrics)
        self.assertEqual(data["app_vsync_fps"], 60)
        self.assertEqual(data["output_decode_ms"]["p95"], 4)
        self.assertEqual(data["surface_interval_ms"]["p50"], 33)
        self.assertEqual(data["release_ms"]["p50"], 1)
        self.assertNotIn("surface_interval_ms", stage_timings(outputs, [], []))

    def test_presentation_probes_verify_real_scheduling_mode(self):
        metrics = dict(audioPlayedFrames=48000, audioVideoSyncEnabled=False, presentationMode="decode")
        validate_audio_mode("decode", [metrics])
        with self.assertRaises(ValueError):
            validate_audio_mode("now", [metrics])
        with self.assertRaises(ValueError):
            validate_audio_mode("timed", [dict(metrics, audioVideoSyncEnabled=True)])
        validate_audio_mode("timed", [dict(metrics, audioVideoSyncEnabled=True, presentationMode="timed")])

    def test_native_4k_profile(self):
        profile = PROFILES["4k"]
        self.assertEqual((profile.width, profile.height, profile.kbps), (3840, 2160, 40000))
        self.assertEqual(profile.source, "--benchmark-scene")
        self.assertNotEqual(profile.name, PROFILES["720p"].name)
        self.assertEqual(PROFILES["720p"].source, "--benchmark-desktop")

    def test_4k60_separates_frame_clocks_and_codecs(self):
        avc = PROFILES["4k60"]
        hevc = PROFILES["4k60-hevc"]
        self.assertEqual((avc.expected, avc.rtp_step), (600, 1500))
        self.assertEqual((hevc.expected, hevc.rtp_step), (600, 1500))
        self.assertEqual((PROFILES["4k"].expected, PROFILES["4k"].rtp_step), (300, 3000))
        self.assertEqual(hevc.kbps, avc.kbps)
        self.assertEqual(PROFILES["4k60-hevc24"].kbps, 24000)
        self.assertNotEqual(PROFILES["4k60-hevc24"].name, hevc.name)
        self.assertEqual(hevc.codec, "hevc")
        self.assertNotEqual(avc.name, hevc.name)
        self.assertNotEqual(avc.name, PROFILES["4k"].name)

    def test_4k_requires_native_scene_and_decoded_dimensions(self):
        cfg = dict(fps=30, width=3840, height=2160, bitrate=40000, benchmark_desktop=False, scene_adapter=42)
        tv = dict(videoWidth=3840, videoHeight=2160, surfaceWidth=3840, surfaceHeight=2160,
                  displayWidth=1920, displayHeight=1080, rendered=1)
        native = dict(tv, displayWidth=3840, displayHeight=2160)
        self.assertEqual(identify_profile(cfg, [native]), PROFILES["4k"])
        self.assertNotEqual(identify_profile(cfg, [tv]).name, PROFILES["4k"].name)
        with self.assertRaises(ValueError):
            identify_profile(cfg, [tv, native])
        with self.assertRaises(ValueError):
            identify_profile(cfg, [dict(tv, videoWidth=1920, videoHeight=1080)])
        with self.assertRaises(ValueError):
            identify_profile(dict(cfg, benchmark_desktop=True), [tv])

    def test_4k60_needs_a_native_60hz_display(self):
        cfg = dict(fps=60, width=3840, height=2160, bitrate=40000, benchmark_desktop=False,
                   codec="hevc", scene_adapter=42)
        native = dict(videoWidth=3840, videoHeight=2160, surfaceWidth=3840, surfaceHeight=2160,
                      displayWidth=3840, displayHeight=2160, displayRefreshHz=59.94, rendered=1)
        self.assertEqual(identify_profile(cfg, [native]), PROFILES["4k60-hevc"])
        scaled = dict(native, displayWidth=1920, displayHeight=1080)
        probe = identify_profile(cfg, [scaled], display_control=True)
        self.assertTrue(probe.name.endswith("-display1920x1080"))
        self.assertEqual(probe.width, 3840)
        for wrong in (native, dict(scaled, surfaceWidth=1920), dict(scaled, videoHeight=1080)):
            with self.assertRaises(ValueError):
                identify_profile(cfg, [wrong], display_control=True)
        for wrong in (dict(displayWidth=1920), dict(displayRefreshHz=30)):
            with self.assertRaises(ValueError):
                identify_profile(cfg, [dict(native, **wrong)])

    def test_fixed_audio_control_still_schedules_video(self):
        fixed = dict(audioTargetReserveMs=0, audioVideoSyncEnabled=True, audioPlayedFrames=48000)
        validate_audio_mode("fixed", [fixed])
        with self.assertRaises(ValueError):
            validate_audio_mode("fixed", [dict(fixed, audioVideoSyncEnabled=False)])
        with self.assertRaises(ValueError):
            validate_audio_mode("fixed", [dict(fixed, audioTargetReserveMs=12)])
        with self.assertRaises(ValueError):
            validate_audio_mode("sync", [fixed])

    def test_surface_fence_survives_missing_codec_callback(self):
        # Only stamp 1 has an aligned MediaCodec callback. Two requests share
        # one presentation, one failed, and one callback expired after release.
        requests = {1: 10, 2: 11, 3: 12, 4: 13, 5: 0}
        fences = {10: 20, 11: 20, 12: None, 13: 21, 0: 22}
        self.assertEqual(presentation_counts(requests, fences, {1}), (2, 1))

    def test_half_rate_cannot_pass_as_4k60(self):
        self.assertFalse(coverage_issues(300, 300, 300, 300))
        self.assertTrue(coverage_issues(600, 300, 300, 300))
        self.assertTrue(coverage_issues(600, 600, 509, 509))
        self.assertTrue(coverage_issues(600, 600, 590, 300))
        self.assertFalse(coverage_issues(600, 600, 595, 590))

    def test_long_run_audio_windows_do_not_overlap(self):
        events = [dict(type="client", host_monotonic_ns=t * 10**9,
                       metrics=dict(audioPlayedFrames=10, audioTimestampAgeMs=2))
                  for t in [14, 15, 17, 25]]
        self.assertEqual(audio_window(events, 15)["samples"], 2)
        self.assertEqual(audio_window(events, 5)["samples"], 1)

    def test_surfaceflinger_layer_labels(self):
        name = "1abc SurfaceView[dev.livingroom.streamlab/.MainActivity](BLAST)#88"
        self.assertEqual(surface_layers([name]), {name})
        self.assertEqual(surface_layers([f"RequestedLayerState{{{name} parentId=22}}",
                                         f"RequestedLayerState{{Background for {name} parentId=88}}",
                                         "SurfaceView[other]#90"]), {name})

    def test_audio_comparison_keeps_totals_separate_from_percentiles(self):
        run = dict(render_to_codec_p95_ms=120, audio_window=dict(audioSilenceFrames=480),
                   stages=dict(audio_buffer_ms=dict(p50=130), compositor_audio_error_ms=dict(p95=10)))
        other = dict(run, render_to_codec_p95_ms=150, audio_window=dict(audioSilenceFrames=960))
        summary = summarize_audio([run, other])
        self.assertEqual(summary["render_to_codec_p95_ms"], 135)
        self.assertEqual(summary["silence_total_ms"], 30)
        self.assertEqual(summary["compositor_audio_error_p95_ms"], 10)
        self.assertIsNone(summarize_audio([dict(run, audio_window={})])["silence_total_ms"])

    def test_alignment_and_stale_clocks(self):
        # The two hosts have different epochs. Callback dispatch is later than presentation.
        capture = dict(render_ns=10_000_000, present_ns=12_000_000, id=7, reused=False)
        host = [90000, 20_000_000, 23_000_000, 29_000_000, 29_200_000]
        client = [90000, 1_031_000_000, 1_032_000_000, 1_033_000_000, 1_041_000_000,
                  1_055_000_000, 1_056_000_000, 1_072_000_000, 0, 0, 0, 0, 1_054_000_000]
        trace = dict(hostMinusClientNs=-1_000_000_000, clockUncertaintyNs=125_000,
                     clockSampleClientNs=1_000_000_000)
        result = join_frame(capture, host, client, trace, {client[12]: 1_057_000_000})
        self.assertEqual(result["render_to_codec_ms"], 46)
        self.assertEqual(result["render_to_compositor_ms"], 47)
        self.assertEqual(result["clock_uncertainty_ms"], .125)
        self.assertEqual(result["compositor_audio_error_ms"], 2)
        queued = join_frame(capture, host, client[:8] + [5, 67] + client[10:], trace, {client[12]: 1_057_000_000})
        self.assertEqual(queued["queued_frames_at_assembly"], 5)
        self.assertEqual(result["encoded_to_assembled_ms"], 3)
        self.assertEqual(result["render_to_audio_target_ms"], 45)
        self.assertEqual(result["requested_hold_ms"], 13)
        self.assertEqual(result["decode_to_target_ms"], 14)
        self.assertEqual(result["receive_to_assembled_ms"], 1)
        self.assertEqual(result["assembled_to_submit_ms"], 1)
        self.assertIsNone(result["input_wait_ms"])
        split = join_frame(capture, host, client + [1_032_750_000], trace, {})
        self.assertEqual(split["input_wait_ms"], .75)
        self.assertEqual(split["input_copy_ms"], .25)
        self.assertIsNone(join_frame(capture, host, client + [1], trace, {})["input_wait_ms"])
        self.assertEqual(result["client_queue_ms"], 2)
        self.assertEqual(result["render_to_decoded_ms"], 31)
        self.assertEqual(result["decode_to_target_ms"], 14)
        self.assertEqual(result["target_to_request_ms"], -1)
        self.assertEqual(result["request_to_compositor_ms"], 3)
        self.assertEqual(result["target_to_compositor_ms"], 2)
        early = join_frame(capture, host, client, trace, {client[12]: 1_053_000_000})
        self.assertEqual(early["target_to_compositor_ms"], -2)
        self.assertEqual(early["compositor_audio_error_ms"], 2)
        self.assertTrue(result["audio_scheduled"])
        immediate = join_frame(capture, host, client[:12] + [0], trace, {})
        self.assertFalse(immediate["audio_scheduled"])
        self.assertIsNone(immediate["compositor_audio_error_ms"])
        now = join_frame(capture, host, client[:5] + [0] + client[6:], trace, {client[12]: 1_057_000_000})
        self.assertFalse(now["audio_scheduled"])
        self.assertIsNone(now["compositor_audio_error_ms"])
        self.assertIsNone(now["target_to_compositor_ms"])
        self.assertIsNone(now["decode_to_target_ms"])
        self.assertEqual(now["render_to_compositor_ms"], 47)
        self.assertIsNone(join_frame(capture, host, client, trace, {})["compositor_audio_error_ms"])
        self.assertIsNone(join_frame(capture, host, client, {}, {}))
        trace["clockSampleClientNs"] += 8_000_000_000
        self.assertIsNone(join_frame(capture, host, client, trace, {}))

    def test_audio_window_excludes_stale_samples_and_counts_resets(self):
        def feedback(seconds, age, ms, silence):
            return dict(type="client", host_monotonic_ns=seconds * 10**9, metrics=dict(
                audioTimestampAgeMs=age, audioPlayedFrames=seconds * 48000,
                audioRingMs=ms, audioSilenceFrames=silence))

        result = audio_window([feedback(4, 2, 0, 0), feedback(5, 2, 20, 480),
                               feedback(6, 800, 0, 960), feedback(7, 4, 30, 120),
                               feedback(15, 2, 0, 960)])
        self.assertEqual(result["samples"], 3)
        self.assertEqual(result["timestamped"], 2)
        self.assertEqual(result["audioRingMs"]["p50"], 25)
        self.assertEqual(result["audioSilenceFrames"], 1080)  # 480 + 480 + 120 after reset

    def test_duplicate_and_missing_source_ids_are_separate(self):
        self.assertEqual(source_counts([7, 8, 8, 10, 11]), (1, 1))
        with self.assertRaises(ValueError):
            source_counts([8, 7])

    def test_regression_and_profile_change(self):
        reference = dict(profile="avd", render_to_codec_p95_ms=80, duplicate_pct=2, source_skipped_pct=1)
        self.assertFalse(compare(reference, reference))
        self.assertTrue(compare(dict(reference, render_to_codec_p95_ms=140), reference))
        self.assertTrue(compare(dict(reference, duplicate_pct=30), reference))
        self.assertTrue(compare(dict(reference, source_skipped_pct=15), reference))
        with self.assertRaises(ValueError):
            compare(dict(reference, profile="other"), reference)


if __name__ == "__main__":
    unittest.main()

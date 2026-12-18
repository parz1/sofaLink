"""Join GPU scene or verified DXGI frames and MediaCodec presentation by RTP timestamp."""
import argparse
from bisect import bisect_left
import csv
import json
import math
from pathlib import Path
import statistics

from latency_profiles import PLAYOUT, PROFILES, audio_backend, audio_selection, playout_profile, presentation_mode, uses_audio_clock


def identify_profile(cfg, metrics, progress="rendered", display_control=False):
    for p in PROFILES.values():
        if cfg.get("hevc_wide_rtp", False) != p.wide_rtp:
            continue
        if cfg.get("hevc_refresh_headers", False) != p.refresh_headers:
            continue
        if (cfg.get("fps"), cfg.get("codec", "avc")) != (p.fps, p.codec):
            continue
        if (cfg.get("width"), cfg.get("height"), cfg.get("bitrate")) != (p.width, p.height, p.kbps):
            continue
        desktop = p.source == "--benchmark-desktop"
        if cfg.get("benchmark_desktop") is not desktop or ("scene_adapter" in cfg) == desktop:
            break
        if not desktop:
            frames = [m for m in metrics if m.get(progress, 0) > 0]
            if not frames or any((m.get("videoWidth"), m.get("videoHeight"),
                                  m.get("surfaceWidth"), m.get("surfaceHeight")) !=
                                 (p.width, p.height, p.width, p.height) for m in frames):
                raise ValueError("Decoder output or Surface does not match GPU scene resolution")
            displays = {(m["displayWidth"], m["displayHeight"]) for m in frames}
            if len(displays) != 1:
                raise ValueError("Virtual display mode changed during playback")
            w, h = displays.pop()
            display_size = (1920, 1080) if display_control else (p.width, p.height)
            if p.fps == 60 and ((w, h) != display_size
                                or any(m.get("displayRefreshHz", 0) < 59 for m in frames)):
                raise ValueError(f"Expected display {display_size} at 59 Hz or faster")
            if (w, h) != (p.width, p.height):
                return p._replace(name=f"{p.name}-display{w}x{h}")
        return p
    raise ValueError("Unsupported latency source or format")


def source_counts(ids):
    deltas = [b - a for a, b in zip(ids, ids[1:])]
    if any(n < 0 for n in deltas):
        raise ValueError("Reordered source IDs")
    return deltas.count(0), sum(max(0, n - 1) for n in deltas)


def join_frame(capture, host, client, trace, fences):
    if len(client) < 13 or client[11] != 0 or client[0] != host[0]:
        return None
    _, received, assembled, submitted, decoded, _, presented, callback = client[:8]
    offset = trace.get("hostMinusClientNs")
    uncertainty = trace.get("clockUncertaintyNs")
    sample = trace.get("clockSampleClientNs")
    if (offset is None or sample is None or uncertainty is None or not 0 <= uncertainty <= 5_000_000
            or abs(sample - presented) > 5_000_000_000
            or not 0 < received <= assembled <= submitted <= decoded <= presented
            or callback <= 0 or received + offset + uncertainty < host[3]):
        return None
    render = capture["render_ns"]
    if presented + offset <= render:
        return None
    input_ready = client[13] if len(client) >= 14 and assembled <= client[13] <= submitted else None
    request = client[12]
    compositor = fences.get(request) if request else None
    target = client[5] if request > 0 and client[5] > 0 else None
    return dict(rtp=host[0], source_id=capture["id"], reused=capture["reused"],
                clock_uncertainty_ms=uncertainty / 1e6,
                render_to_request_ms=(request + offset - render) / 1e6 if request > 0 else None,
                render_to_codec_ms=(presented + offset - render) / 1e6,
                render_to_compositor_ms=(compositor + offset - render) / 1e6 if compositor else None,
                render_to_present_call_ms=(capture["present_ns"] - render) / 1e6 if "present_ns" in capture else None,
                render_to_encoded_ms=(host[3] - render) / 1e6,
                encoding_ms=(host[3] - host[2]) / 1e6,
                encoded_to_receive_ms=(received + offset - host[3]) / 1e6,
                encoded_to_assembled_ms=(assembled + offset - host[3]) / 1e6,
                render_to_audio_target_ms=(target + offset - render) / 1e6 if target else None,
                receive_to_assembled_ms=(assembled - received) / 1e6,
                input_wait_ms=(input_ready - assembled) / 1e6 if input_ready else None,
                input_copy_ms=(submitted - input_ready) / 1e6 if input_ready else None,
                assembled_to_submit_ms=(submitted - assembled) / 1e6,
                client_queue_ms=(submitted - received) / 1e6,
                queued_frames_at_assembly=client[8],
                decode_ms=(decoded - submitted) / 1e6,
                render_to_decoded_ms=(decoded + offset - render) / 1e6,
                decode_to_compositor_ms=(compositor - decoded) / 1e6 if compositor else None,
                audio_scheduled=target is not None,
                decode_to_target_ms=(target - decoded) / 1e6 if target else None,
                target_to_request_ms=(request - target) / 1e6 if target else None,
                request_to_compositor_ms=(compositor - request) / 1e6 if compositor else None,
                target_to_compositor_ms=(compositor - target) / 1e6 if compositor and target else None,
                compositor_audio_error_ms=abs(compositor - target) / 1e6 if compositor and target else None,
                audio_buffer_ms=client[10] / 1000,
                requested_hold_ms=max(0, request - decoded) / 1e6 if request > 0 else None,
                decode_to_present_ms=(presented - decoded) / 1e6,
                receive_to_present_ms=(presented - received) / 1e6)


def compositor_sample(frames, p95):
    """An actual frame near P95. Adding unrelated marginal percentiles is invalid."""
    if p95 is None:
        return None
    return min((f for f in frames if f["render_to_compositor_ms"] is not None),
               key=lambda f: abs(f["render_to_compositor_ms"] - p95), default=None)


def compare(current, baseline):
    if current["profile"] != baseline["profile"]:
        raise ValueError("Incompatible latency profiles")
    issues = []
    for key, margin in (("render_to_codec_p95_ms", 10), ("duplicate_pct", 5), ("source_skipped_pct", 5)):
        limit = baseline[key] + max(margin, .25 * baseline[key])
        if current[key] > limit:
            issues.append(f"{key} {current[key]:.2f} exceeds {limit:.2f}")
    return issues


def distribution(values):
    return dict(p50=round(statistics.median(values), 3),
                p95=round(statistics.quantiles(values, n=100, method="inclusive")[94], 3))


def decoder_gaps(outputs, keyframes, step, source_ids=None):
    """Compare adjacent media slots only. Missing telemetry is not a decode stall."""
    if source_ids is not None:
        outputs = {source_ids[stamp]: row for stamp, row in outputs.items()}
        keyframes = {source_ids[stamp] for stamp in keyframes if stamp in source_ids}
        step = 1
    gaps = {stamp: (row[2] - outputs[stamp-step][2]) / 1e6 for stamp, row in outputs.items()
            if stamp-step in outputs and row[2] > outputs[stamp-step][2]}
    idr = [gap for stamp, gap in gaps.items() if stamp in keyframes]
    return dict(idr_samples=len(idr), idr_gap_p50_ms=round(statistics.median(idr), 3) if idr else None,
                idr_stalls=sum(gap >= 100 for gap in idr),
                non_idr_stalls=sum(gap >= 100 for stamp, gap in gaps.items() if stamp not in keyframes))


def cadence(metrics, fps):
    """Count non-overlapping ~1 s intervals with half-rate UI and healthy video output."""
    samples = sorted((m for m in metrics if all(key in m for key in
                      ("observedClientNs", "vsyncCount", "decodedOutputs", "displayRefreshHz"))),
                     key=lambda m: m["observedClientNs"])
    retries = [m["refreshRetries"] for m in samples if "refreshRetries" in m]
    covered = half = 0
    if samples:
        start = samples[0]
        for end in samples[1:]:
            seconds = (end["observedClientNs"] - start["observedClientNs"]) / 1e9
            if seconds < 0.95:
                continue
            if seconds < 1.5:
                covered += seconds
                ticks = (end["vsyncCount"] - start["vsyncCount"]) / seconds
                decoded = (end["decodedOutputs"] - start["decodedOutputs"]) / seconds
                if fps == 60 and end["displayRefreshHz"] >= 59 and decoded >= 50 and 26 <= ticks <= 34:
                    half += seconds
            start = end
    return dict(half_rate_seconds=round(half, 3) if covered else None,
                observed_seconds=round(covered, 3), refresh_retries=max(retries, default=None))


def max_draw_gap_ms(hosts):
    """Adjacent draw starts within a window, including frames missing from client traces."""
    starts = sorted(r[1] for r in hosts.values())
    if len(starts) < 2:
        return None
    return round(max(b - a for a, b in zip(starts, starts[1:])) / 1e6, 3)


def validate_store_trace(text, min_samples):
    if text.count("Tasks:") < min_samples or "dev.livingroom.streamlab" not in text:
        raise ValueError("Incomplete guest CPU trace for Play Store isolation")
    if "com.android.vending" in text:
        raise ValueError("Play Store observed during isolated capture")


def refresh_timings(events, hosts, outputs):
    stamps = [e["rtp"] for e in events if e["type"] == "hevc_idr" and e.get("vps") and e["rtp"] in hosts]
    rows = [outputs[t] for t in stamps if t in outputs]
    result = dict(header_idrs=len(stamps), decoded=len(rows), reused=sum(r[14] for r in rows if len(r) >= 15))
    if len(rows) >= 2:
        result["submit_to_output_ms"] = distribution([(r[2] - r[1]) / 1e6 for r in rows])
    return result


def stage_timings(outputs, presentations, metrics):
    """Android-local stages measured even when no render callback arrives."""
    data = {}
    if len(outputs) >= 2:
        data["output_decode_ms"] = distribution([(row[2] - row[1]) / 1e6 for row in outputs])
        data["release_ms"] = distribution([(row[4] - row[2]) / 1e6 for row in outputs])
    # v2 output traces cover every decoded output, including suppressed frames.
    # Split time only at observable scheduler events, without assigning FIFO
    # backlog and handler wakeup latency to MediaCodec.
    pressure = [r for r in outputs if len(r) >= 14 and 0 < r[7] <= r[8] <= r[1]]
    if len(pressure) >= 2:
        data["pressure_samples"] = len(pressure)
        if all(len(r) >= 15 for r in pressure):
            data["reused_headers"] = sum(r[14] for r in pressure)
        data["expanded_outputs"] = sum(r[13] > 3 for r in pressure)
        data["peak_queue_depth"] = max(r[12] for r in pressure)
        for stage, values in (
            ("all_input_wait", [r[8] - r[7] for r in pressure]),
            ("fifo_handler", [r[8] - r[7] - r[9] - r[10] for r in pressure]),
            ("no_input", [r[9] for r in pressure]),
            ("no_credit", [r[10] for r in pressure]),
            ("submit_call", [r[11] for r in pressure]),
        ):
            data[stage + "_ms"] = distribution([v / 1e6 for v in values])
        worst = max(pressure, key=lambda r: r[8] - r[7])
        data["worst_input"] = dict(rtp=worst[0], queue_depth=worst[12],
                                   wait_ms=(worst[8] - worst[7]) / 1e6,
                                   fifo_handler_ms=(worst[8] - worst[7] - worst[9] - worst[10]) / 1e6,
                                   no_input_ms=worst[9] / 1e6, no_credit_ms=worst[10] / 1e6)
    # Immediate fallback records "now" as target, but has no surface request.
    # Retain a real audio target even for frames suppressed before presentation.
    clocked = [row for row in outputs if len(row) >= 7 and row[3] > 0 and (row[6] > 0 or not row[5])]
    if clocked:
        data["clocked_outputs"] = len(clocked)
        data["outputs_past_target"] = sum(row[2] > row[3] for row in clocked)
        data["late_suppressed"] = sum(not row[5] for row in clocked)
    times = sorted(set(presentations))
    if len(times) >= 2:
        gaps = [(b - a) / 1e6 for a, b in zip(times, times[1:])]
        data["surface_interval_ms"] = dict(p50=round(statistics.median(gaps), 3))
        if len(gaps) >= 2:
            data["surface_interval_ms"] = distribution(gaps)
    counts = sorted((m["observedClientNs"], m["vsyncCount"]) for m in metrics
                    if "observedClientNs" in m and "vsyncCount" in m)
    if counts and counts[-1][0] > counts[0][0]:
        data["app_vsync_fps"] = round((counts[-1][1] - counts[0][1]) * 1e9 / (counts[-1][0] - counts[0][0]), 2)
    return data


def surface_control(sample, rows, profile, start):
    """A dedicated SurfaceView drawing at Choreographer cadence, without media."""
    first = sample["startNs"] + start * 10**9
    end = first + 10**10
    if sample["endNs"] < end or (sample["width"], sample["height"]) != (profile.width, profile.height):
        raise ValueError("Incomplete or wrong-sized SurfaceView control")
    times = {present for _, present, _ in rows if first <= present < end}
    posted = sum(first <= t < end for t in sample["posts"])
    if not times or not posted:
        raise ValueError("Missing SurfaceView control samples")
    return dict(start_second=start, posted_fps=posted / 10, compositor_fps=len(times) / 10,
                **stage_timings([], times, []))


def audio_window(events, start=5):
    # Client snapshots are sampled much less frequently than frame traces.
    # Never count a stale timestamp or pre-start zero as a short queue.
    window = [e["metrics"] for e in events if e["type"] == "client"
              and start * 10**9 <= e["host_monotonic_ns"] < (start + 10) * 10**9]
    valid = [m for m in window if m.get("audioPlayedFrames", 0) > 0
             and m.get("audioTimestampAgeMs", 501) <= 500]
    audio = dict(samples=len(window), timestamped=len(valid), cumulative={})
    # Attribute a counter increase to the snapshot where it was first seen.
    # Keep the last pre-window snapshot so startup and measurement never overlap.
    previous = next((e["metrics"] for e in reversed(events) if e["type"] == "client"
                     and e["host_monotonic_ns"] < start * 10**9), {})
    if start == 5 and previous:
        audio["startup"] = {k: previous[k] for k in (
            "audioPlayedFrames", "audioPrerollDrops", "audioMaxWriteGapNs", "audioFirstXrunAfterNs",
            "audioPeakRatePpm", "audioRateChanges", "audioArmTimeNs", "audioMaxTrackWriteNs",
            "audioFirstXrunGapNs", "audioFirstXrunSinceDropNs", "audioFirstXrunReserveMs",
            "audioFirstXrunRatePpm") if k in previous}
    track = any(m.get("audioBackend") == "AudioTrack" for m in window)
    native_stats = ("audioRingMs", "audioDeviceQueueMs", "audioTimestampGapMs", "audioRatePpm", "audioTargetReserveMs")
    if track:
        audio["audioBackend"] = "AudioTrack"
    for key in (("audioRatePpm", "audioTargetReserveMs") if track else native_stats):
        values = [m[key] for m in valid if key in m]
        if len(values) > 1:
            audio[key] = distribution(values)
    for key in ("audioUnderruns", "audioSourceUnderruns", "audioSilenceFrames",
                "audioResets", "audioNetworkDrops", "audioDiscardedFrames", "audioClockDrops"):
        if track and key in ("audioSourceUnderruns", "audioSilenceFrames", "audioClockDrops"):
            continue
        values = [m[key] for m in window if key in m]
        if values:
            audio["cumulative"][key] = values[-1]
            if key in previous:
                if start == 5:
                    audio.setdefault("startup", {})[key] = previous[key]
                values.insert(0, previous[key])
        if len(values) > 1:
            # Older clients zeroed some counters on flush.
            audio[key] = sum(b - a if b >= a else b for a, b in zip(values, values[1:]))
    return audio


def explain_budget(frames, limit_ms, refresh_hz, requests=None):
    """Project fences by nominal periods. Even a free request cannot guarantee presentation."""
    if not limit_ms or not refresh_hz or refresh_hz <= 0:
        return None
    period = 1000 / refresh_hz
    counts = dict(matched=0, within=0, decoded_late=0, audio_too_late=0,
                  no_suitable_slot=0, earlier_slot_possible=0)
    if requests is not None:
        slots = sorted(requests.values())
        counts.update(earlier_slot_occupied=0, earlier_exceeds_lead=0)
    for f in frames:
        present, decoded, target = (f["render_to_" + k + "_ms"] for k in
                                    ("compositor", "decoded", "audio_target"))
        if None in (present, decoded, target):
            continue
        counts["matched"] += 1
        if present <= limit_ms:
            counts["within"] += 1
        elif decoded > limit_ms:
            counts["decoded_late"] += 1
        elif target - 25 > limit_ms:
            counts["audio_too_late"] += 1
        else:
            latest = min(limit_ms, target + 25)
            advance = math.ceil((present - latest) / period) * period
            if present - advance < max(decoded, target - 25):
                counts["no_suitable_slot"] += 1
                continue
            if requests is not None:
                # Include adjacent windows and requests without a presentation fence.
                candidate = requests[f["rtp"]] - round(advance * 1e6)
                index = bisect_left(slots, candidate - 1_000_000)
                if index < len(slots) and slots[index] <= candidate + 1_000_000:
                    counts["earlier_slot_occupied"] += 1
                    continue
                if target - (f["render_to_request_ms"] - advance) > 12.5:
                    counts["earlier_exceeds_lead"] += 1
                    continue
            counts["earlier_slot_possible"] += 1
    return counts if counts["matched"] else None


def budget_issues(run, limit_ms):
    if limit_ms is None:
        return []
    p95 = run["stages"].get("render_to_compositor_ms", {}).get("p95")
    if p95 is None or run["compositor_matches"] < .85 * run["expected"]:
        return ["insufficient matched compositor frames for latency budget"]
    return [] if p95 <= limit_ms else [f"compositor P95 {p95} ms exceeds {limit_ms} ms"]


def playout_issues(audio, error_p95, require_startup=False):
    issues = []
    if require_startup:
        startup = audio.get("startup", {})
        if not startup.get("audioPlayedFrames", 0):
            issues.append("missing playback evidence before 5s")
        for counter in ("audioUnderruns", "audioResets"):
            if startup.get(counter) != 0:
                issues.append(f"startup {counter}={startup.get(counter)}")
    if audio.get("audioDiscardedFrames", 0):
        issues.append(f"discarded {audio['audioDiscardedFrames']} audio frames during playback")
    if audio.get("timestamped", 0) < 2:
        issues.append("missing audio playback timestamps")
    for counter in ("audioUnderruns", "audioResets", "audioClockDrops"):
        if counter == "audioClockDrops" and audio.get("audioBackend") == "AudioTrack":
            continue
        if audio.get(counter) != 0:
            issues.append(f"{counter}={audio.get(counter)}")
    # Keep a fast but visibly misaligned experiment from winning a comparison.
    if error_p95 is None or error_p95 > 25:
        issues.append(f"AV error P95 {error_p95} ms (limit 25 ms)")
    return issues


def validate_decoder_mode(expected, metrics):
    # Captures before callback support used polling exclusively.
    if expected not in ("poll", "async", "deadline", "adaptive") or {m.get("decoderMode", "poll") for m in metrics} != {expected}:
        raise ValueError(f"Expected decoder mode {expected} throughout playback")


def validate_audio_mode(mode, metrics):
    coordinated = mode == "coordinated"
    if coordinated:
        mode = "interactive"
    played = [m for m in metrics if m.get("audioPlayedFrames", 0) > 0]
    if not played or any(m.get("audioVideoSyncEnabled") is not uses_audio_clock(mode)
                         or m.get("presentationMode", "vsync") != presentation_mode(mode) for m in played):
        raise ValueError("Missing playback or wrong video scheduling mode")
    if mode in PLAYOUT:
        backend = audio_backend(mode)
        if any(m.get("audioSelection") != audio_selection(mode) or m.get("audioBackend") != backend for m in played):
            raise ValueError("Requested playout path not active")
        expected_frames = PLAYOUT[mode].buffer_ms * 48
        if any(m.get("audioOutputBufferFrames") != expected_frames for m in played):
            raise ValueError(f"Expected {expected_frames} output frames for {mode}")
        revisions = {m.get("playoutRevision", 1) for m in played}
        smooth = coordinated and revisions in ({11}, {12}, {13})
        startup = smooth or (coordinated and revisions in ({6}, {7}, {8}, {9}, {10}))
        balanced = startup or (mode == "interactive" and revisions in ({3}, {4}, {5}))
        rates = (-2500, 0, 5000) if balanced else (0, 5000)
        if smooth:
            rates = range(-2500, 25001, 250)
            first = min(m["observedClientNs"] for m in played)
            for m in played:
                peak = m.get("audioPeakRatePpm", -1)
                if (peak not in range(0, 25001, 250) or m.get("audioRateChanges", -1) < 0
                        or m.get("audioDiscardedFrames", -1) < 0):
                    raise ValueError("Missing or unbounded resampling telemetry")
                if m["observedClientNs"] - first > 4_250_000_000 and m.get("audioRatePpm", 0) > 5000:
                    raise ValueError("Startup resampling persisted after warmup")
        elif startup:
            rates += (10000,)
            first = min(m["observedClientNs"] for m in played)
            if any(m["audioRatePpm"] == 10000 and m["observedClientNs"] - first > 4_250_000_000
                   for m in played):
                raise ValueError("Startup correction persisted after warmup")
        if mode in ("coupled", "tuned", "interactive") and any(m.get("audioRatePpm") not in rates for m in played):
            raise ValueError("Missing or unbounded AudioTrack correction")
        if mode == "interactive" and any(m.get("audioStartThresholdFrames") != 2880 for m in played):
            raise ValueError("Unexpected AudioTrack startup threshold")
        if mode in ("coupled", "interactive"):
            if balanced:
                allowed = (96, 98, 99) if revisions == {5} or startup else (98, 99)
            elif revisions == {2}:
                allowed = (96, 99, 102)
            else:
                allowed = (84, 90, 96) if mode == "coupled" and revisions == {1} else ()
            if any(m.get("audioTargetReserveMs") not in allowed for m in played):
                raise ValueError("Unexpected coupled reserve target or mixed controller versions")
        if backend == "AudioTrack":
            return
    # Old reference logs predate the adaptive controller and lack this field.
    if mode == "fixed" or any("audioTargetReserveMs" in m for m in played):
        targets = [m.get("audioTargetReserveMs", -1) for m in played]
        if min(targets) < 0 or (max(targets) == 0) != (mode == "fixed"):
            raise ValueError("AAudio controller does not match requested test mode")


def presentation_counts(requests, fences, aligned):
    """Count distinct SurfaceFlinger presentations independently of render callbacks."""
    seen = {fences[t] for t in requests.values() if t and fences.get(t)}
    paired = {fences[t] for stamp, t in requests.items() if stamp in aligned and t and fences.get(t)}
    return len(seen), len(paired)


def coverage_issues(expected, hosts, aligned, distinct_presentations):
    issues = []
    if hosts < expected * .95:
        issues.append(f"only {hosts}/{expected} host frames")
    if aligned < expected * .85:
        issues.append(f"only {aligned}/{expected} aligned frames")
    if expected == 600 and distinct_presentations is not None and distinct_presentations < expected * .95:
        issues.append(f"only {distinct_presentations}/{expected} distinct compositor presentations")
    return issues


def audio_phase_samples(policy, metrics, phase):
    guided = policy == "audio"
    if policy not in ("audio", "fixed") or {m.get("audioPhase", False) for m in metrics} != {guided}:
        raise ValueError("Unexpected TV audio phase policy")
    samples = []
    for entry in phase.values():
        delay = entry.get("audio_delay_ns")
        if delay is not None:
            if not guided or not 82_000_000 <= delay <= 85_000_000:
                raise ValueError("Unexpected host audio phase delay")
            if entry["active"]:
                samples.append(delay / 1e6)
    return samples


def phase_bridge(mode, metrics, expected):
    # Historical coordinated traces predate the TV-side bridge limit.
    observed = {m.get("phaseBridgeLimit") for m in metrics}
    if expected is None and observed == {None}:
        return None
    if mode != "coordinated" or expected != "3" or observed != {3}:
        raise ValueError("Unexpected TV phase scheduling policy")
    return 3


def phase_samples(mode, cfg, events, stamps):
    if mode != "coordinated":
        if "phase_request_delay_ns" in cfg:
            raise ValueError("Unexpected host phase scheduling")
        return {}
    if cfg.get("phase_request_delay_ns") not in (82_000_000, 85_000_000):
        raise ValueError("Missing coordinated host configuration")
    samples = {e["rtp"]: e for e in events if e["type"] == "frame_phase"}
    for event in events:
        if event["type"] == "host_frames" and "phase" in event:
            sample = event["phase"]
            if sample["rtp"] != event["rows"][0][0]:
                raise ValueError("Mismatched draw and encode timestamps")
            samples[sample["rtp"]] = sample
    if any(t not in samples for t in stamps):
        raise ValueError("Missing host draw schedule")
    return {t: samples[t] for t in stamps}


def analyze(folder, mode, events, start, limit_ms=None, session_presentations=None):
    suffix = "" if start == 5 else f"-{start}s"
    first, end = start * 90000, (start + 10) * 90000
    cfg = events[0]
    required = dict(type="configuration", backend="direct",
                    nvenc_multipass=0, nvenc_async=False,
                    audioRate=48000, encoder_profile="main" if cfg.get("codec") == "hevc" else "baseline", encoder_preset="p4",
                    test_tone=True, diagnostics=True)
    if (any(cfg.get(k) != v for k, v in required.items()) or events[-1]["type"] != "host_stopped"
            or any(e["session_id"] != cfg["session_id"] for e in events)):
        raise ValueError("Unexpected desktop benchmark configuration, session or exit")
    metrics = [e["metrics"] for e in events if e["type"] == "client"]
    decode_only = mode == "decode"
    progress = "decodedOutputs" if decode_only else "rendered"
    profile = identify_profile(cfg, metrics, progress, (folder / "display-control").exists())
    validate_audio_mode(mode, metrics)
    marker = folder / "decoder-mode.txt"
    decoder_mode = marker.read_text(encoding="utf8").strip() if marker.exists() else "poll"
    validate_decoder_mode(decoder_mode, metrics)
    decoder = "c2.goldfish.hevc.decoder" if profile.codec == "hevc" else "c2.goldfish.h264.decoder"
    if not any(m.get("audioPlayedFrames", 0) > 0 and m.get(progress, 0) > 0
               and m.get("audioVideoSyncEnabled") is uses_audio_clock(mode)
               and m.get("audioBackend") == audio_backend(mode) and m.get("decoder") == decoder
               and m.get("videoMime", "video/avc") == "video/" + profile.codec
               for m in metrics):
        raise ValueError(f"Missing {mode} AVD playback with the expected decoder and audio backend")
    captures = {e["rtp"]: e for e in events if e["type"] == "desktop_frame"
                and first <= e["rtp"] < end}
    hosts = {r[0]: r for e in events if e["type"] == "host_frames"
             for r in e["rows"] if first <= r[0] < end}
    phase = phase_samples(mode, cfg, events, hosts)
    policy_file = folder / "phase-policy.txt"
    policy = policy_file.read_text(encoding="utf8").strip() if policy_file.exists() else "fixed"
    bridge_marker = folder / "phase-bridge.txt"
    bridge = phase_bridge(mode, metrics, bridge_marker.read_text().strip() if bridge_marker.exists() else None)
    if not cfg["benchmark_desktop"]:
        # Direct records capture just before Video.prepare draws the indexed scene.
        # No DXGI acquisition, readback, or window Present exists in this path.
        captures = {stamp: dict(id=phase[stamp]["source_id"] if phase else stamp // profile.rtp_step,
                                render_ns=row[1], reused=False)
                    for stamp, row in hosts.items()}
    if not hosts or hosts.keys() != captures.keys():
        raise ValueError("Insufficient host frame coverage")
    stamps = sorted(hosts)
    duplicates, skipped = source_counts([captures[t]["id"] for t in stamps])
    fences = {}
    for requested, present, _ in json.loads((folder / "surface.json").read_text()):
        if requested in fences and fences[requested] != present:
            fences[requested] = None
        else:
            fences[requested] = present
    matched = {}
    session_requests = {}
    outcomes = {}
    outputs = {}
    for event in events:
        if event["type"] != "client_frames":
            continue
        trace = event["trace"]
        if trace["sessionId"] != cfg["session_id"]:
            continue
        for output in trace.get("outputs", []):
            if output[0] in hosts:
                outputs[output[0]] = output
            if len(output) > 6 and output[6] > 0:
                session_requests[output[0]] = output[6]
        for client in trace["rows"]:
            stamp = client[0]
            if len(client) < 13:
                continue
            if client[12] > 0:
                session_requests[stamp] = client[12]
            if stamp not in hosts:
                continue
            outcomes[stamp] = client[11]
            row = join_frame(captures[stamp], hosts[stamp], client, trace, fences)
            if row:
                matched[stamp] = row
    requests = {t: ts for t, ts in session_requests.items() if t in hosts}
    released = sum(row[5] for row in outputs.values())
    if decode_only and (released or requests or any(m.get("rendered", 0) for m in metrics)):
        raise ValueError("Unexpected presentation during decoder isolation")
    frames = [matched[t] for t in sorted(matched)]
    if frames:
        with (folder / f"frames{suffix}.csv").open("w", encoding="utf8", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=frames[0].keys())
            writer.writeheader()
            writer.writerows(frames)
    # Keep host timing independent of client callbacks and presentation drops.
    stages = {"host_encoding_ms": distribution([(r[3] - r[2]) / 1e6 for r in hosts.values()])}
    samples = [e["metrics"] for e in events if e["type"] == "client"
               and start * 10**9 <= e["host_monotonic_ns"] < (start + 10) * 10**9]
    stages["send_window"] = cfg.get("send_window", 0)
    stages["log_mode"] = cfg.get("log_mode", "legacy")
    stages["max_draw_gap_within_window_ms"] = max_draw_gap_ms(hosts)
    presentations = [fences[t] for t in requests.values() if fences.get(t)]
    if session_presentations is not None:
        session_presentations.update(presentations)
    stages.update(stage_timings(list(outputs.values()), presentations, samples))
    for field in frames[0] if frames else ():
        values = [f[field] for f in frames if f[field] is not None]
        if (field.endswith("_ms") or field == "queued_frames_at_assembly") and len(values) > 1:
            stages[field] = distribution(values)
    scheduled = sum(f["audio_scheduled"] for f in frames)
    fresh = [r for r in captures.values() if not r["reused"]]
    if cfg["benchmark_desktop"] and len(fresh) < profile.expected // 2:
        raise ValueError("Insufficient fresh desktop frames")
    if cfg["benchmark_desktop"]:
        stages["present_call_to_acquire_ms"] = distribution(
            [(r["capture_ns"] + r["acquire_ns"] - r["present_ns"]) / 1e6 for r in fresh])
        stages["acquire_to_conversion_ms"] = distribution(
            [sum(r[k + "_ns"] for k in ("acquire", "copy_readback", "verify", "convert_wait")) / 1e6
             for r in fresh])
        for field in ("acquire", "copy_readback", "verify", "convert_wait"):
            values = [r[field + "_ns"] / 1e6 for r in fresh]
            stages[field + "_ms"] = distribution(values)
    repeated_presentations, _ = source_counts([f["source_id"] for f in frames])
    tv = next(m for m in reversed(metrics) if m.get(progress, 0))
    dimensions = {k: tv.get(k) for k in ("videoWidth", "videoHeight", "surfaceWidth", "surfaceHeight",
                                         "displayWidth", "displayHeight", "displayRefreshHz")}
    output = {k: tv.get(k) for k in ("audioBackend", "audioSelection", "audioOutputMode",
                                     "audioOutputBurstFrames", "audioOutputBufferFrames", "audioOutputCapacityFrames",
                                     "audioStartThresholdFrames")}
    distinct, paired = presentation_counts(requests, fences, matched) if mode not in ("immediate", "decode") else (None, None)
    if decode_only:
        issues = [f"only {n}/{profile.expected} {label} frames" for n, label in
                  ((len(hosts), "host"), (len(outputs), "decoded")) if n < .95 * profile.expected]
    else:
        issues = coverage_issues(profile.expected, len(hosts), len(matched), distinct)
    refresh = refresh_timings(events, hosts, outputs)
    if (folder / "guest-cpu.txt").exists():
        stages["guest_cpu_trace"] = True
    if (folder / "store-isolated").exists():
        stages["store_isolated"] = True
    if refresh["header_idrs"] or (folder / "refresh-probe").exists():
        stages["refresh"] = refresh
    if (folder / "refresh-probe").exists():
        stages["refresh_probe"] = True
        if refresh["header_idrs"] < 6 or refresh["decoded"] < 6:
            issues.append("incomplete HEVC keyframe probe")
        if decoder_mode == "adaptive" and refresh["reused"] < 6:
            issues.append("incomplete warm decoder parameter reuse")
    if decoder_mode == "adaptive" and stages.get("pressure_samples", 0) < .95 * profile.expected:
        issues.append("missing adaptive decoder timing samples")
    encoded = [row for e in events if e["type"] == "encoder_frames"
               for row in e["rows"] if start * 10**9 <= row[1] < (start + 10) * 10**9]
    bitrate = round(sum(r[2] for r in encoded) * 8 / 10_000_000, 3) if len(encoded) == len(hosts) else None
    keyframes = {round(r[1] * 90000 / 1e9) for r in encoded if r[3]}
    if phase:
        # PTS quantization can move a keyframe by one RTP tick.
        keyframes = {e["rtp"] for e in events if e["type"] == "hevc_idr" and e["rtp"] in hosts}
        delays = audio_phase_samples(policy, metrics, phase)
        if policy == "audio":
            stages["audio_phase_frames"] = len(delays)
            if len(delays) < .95 * len(hosts):
                issues.append(f"audio phase feedback active on only {len(delays)}/{len(hosts)} frames")
            if len(delays) > 1:
                stages["phase_goal_ms"] = distribution(delays)
        active = sum(e["active"] for e in phase.values())
        if active < len(hosts) * .95:
            issues.append(f"host phase feedback active on only {active}/{len(hosts)} frames")
        if len(phase) > 1:
            stages["host_phase_shift_ms"] = distribution([e["shift_ns"] / 1e6 for e in phase.values()])
            stages["draw_late_ms"] = distribution([(hosts[t][1] - e["deadline_ns"]) / 1e6 for t, e in phase.items()])
    gaps = decoder_gaps(outputs, keyframes, profile.rtp_step,
                        {t: e["source_id"] for t, e in phase.items()} if phase else None)
    headers = [e["vps"] for e in events if e["type"] == "hevc_idr" and first <= e["rtp"] < end]
    if headers:
        gaps.update(idr_with_vps=sum(headers), idr_without_vps=len(headers) - sum(headers))
    writes = [e["write_ns"] / 1e6 for e in events if e["type"] == "nvenc_timing"
              and start * 10**9 <= e["pts_ns"] < (start + 10) * 10**9 and "write_ns" in e]
    if len(writes) > 1:
        stages["udp_write_ms" if cfg.get("transport") == "udp" else "tcp_write_ms"] = distribution(writes)
    result = dict(session=folder.name, start_second=start, coverage_issues=issues, encoded_mbps=bitrate, distinct_presentations=distinct,
                  compositor_fps=distinct / 10 if distinct is not None else None,
                  profile=playout_profile(profile.name, mode, cfg.get("phase_request_delay_ns"), bridge, policy),
                  reference_profile=profile.name,
                  expected=profile.expected, dimensions=dimensions, mode=mode,
                  cadence=cadence(samples, profile.fps),
                  phase_active_frames=sum(e["active"] for e in phase.values()),
                  host_frames=len(stamps), source_skipped=skipped,
                  source_duplicates=duplicates, duplicate_pct=100 * duplicates / len(stamps),
                  source_skipped_pct=100 * skipped / (len(stamps) - duplicates + skipped),
                  reused=sum(e["reused"] for e in captures.values()), aligned=len(frames),
                  repeated_presentations=repeated_presentations, missing_client_traces=len(hosts)-len(outcomes),
                  decoded_outputs=len(outputs), released_for_render=released, decoder_gaps=gaps,
                  decoder_mode=decoder_mode,
                  playout_revision=tv.get("playoutRevision", 1) if mode in ("coupled", "interactive", "coordinated") else None,
                  decoder_session_totals={k: tv.get(k) for k in ("decoderResets", "queueDrops", "keyframeRequests",
                                                                 "deadlineSkips", "videoLateDrops", "lostPackets")},
                  deadline_skips=sum(n == 7 for n in outcomes.values()),
                  late_drops=sum(n == 3 for n in outcomes.values()),
                  recovery_drops=sum(n in (1, 2, 4) for n in outcomes.values()),
                  expired_callbacks=sum(n == 5 for n in outcomes.values()),
                  paired_presentations=paired,
                  budget_breakdown=explain_budget(frames, limit_ms, dimensions.get("displayRefreshHz"),
                                                  session_requests if mode == "coordinated" else None),
                  compositor_p95_example=compositor_sample(frames, stages.get("render_to_compositor_ms", {}).get("p95")),
                  audio_output=output,
                  audio_window=audio_window(events, start), audio_scheduled=scheduled,
                  compositor_matches=sum(f["render_to_compositor_ms"] is not None for f in frames),
                  render_to_codec_p95_ms=stages.get("render_to_codec_ms", {}).get("p95"), stages=stages)
    (folder / f"summary{suffix}.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf8")
    return result


def summarize_playout(runs, limit_ms=None):
    """Report equal-weight 10 s windows. Never hide gaps or sum stage percentiles."""
    fps = [r["compositor_fps"] for r in runs]
    result = dict(profile=runs[0]["profile"], windows=len(runs),
                  mean_compositor_fps=None if None in fps else round(statistics.mean(fps), 3))
    result["min_compositor_fps"] = None if None in fps else min(fps)
    p95s = [r["stages"].get("render_to_compositor_ms", {}).get("p95") for r in runs]
    result["worst_compositor_p95_ms"] = None if None in p95s else max(p95s)
    if all("audio_phase_frames" in r["stages"] for r in runs):
        guided = [r["stages"]["audio_phase_frames"] for r in runs]
        result["audio_phase_frames"] = sum(guided)
        result["min_audio_phase_pct"] = round(min(100 * n / r["host_frames"]
                                                    for n, r in zip(guided, runs)), 3)
    half = [r.get("cadence", {}).get("half_rate_seconds") for r in runs]
    result["half_rate_seconds"] = None if None in half else round(sum(half), 3)
    if all("acceptance_issues" in r for r in runs):
        result["passed_windows"] = sum(not r["acceptance_issues"] for r in runs)
        # Keep the original command exit status (the primary path is gated)
        # while scoring both sides of a comparison against the same limit.
        if limit_ms is not None:
            result["passed_with_budget"] = sum(not r["acceptance_issues"] and not budget_issues(r, limit_ms)
                                               for r in runs)
            if all(r.get("budget_breakdown") for r in runs):
                result["budget_breakdown"] = {
                    key: sum(r["budget_breakdown"][key] for r in runs)
                    for key in runs[0]["budget_breakdown"]
                }
    warmup = [r["audio_window"].get("startup", {}).get("audioUnderruns")
              for r in runs if r.get("start_second") == 5]
    result["startup_underruns"] = sum(warmup) if warmup and None not in warmup else None
    for key, counter in (("device_underruns", "audioUnderruns"), ("resets", "audioResets"),
                         ("network_drops", "audioNetworkDrops")):
        counts = [r.get("audio_window", {}).get(counter) for r in runs]
        result[key] = None if None in counts else sum(counts)
    for key in ("deadline_skips", "late_drops", "recovery_drops", "missing_client_traces"):
        result[key] = sum(r[key] for r in runs) if all(key in r for r in runs) else None
    for key in ("clocked_outputs", "outputs_past_target", "late_suppressed"):
        result[key] = sum(r["stages"][key] for r in runs) if all(key in r["stages"] for r in runs) else None
    for stage, percentile in (("input_wait", "p95"), ("input_copy", "p95"), ("decode", "p95"),
                              ("render_to_compositor", "p95"), ("compositor_audio_error", "p95"),
                              ("encoded_to_assembled", "p95"), ("assembled_to_submit", "p95"),
                              ("render_to_audio_target", "p50"), ("render_to_decoded", "p50"), ("decode_to_target", "p50"),
                              ("target_to_compositor", "p50"), ("requested_hold", "p50"), ("audio_buffer", "p50")):
        values = [r["stages"].get(stage + "_ms", {}).get(percentile) for r in runs]
        result[f"{stage}_{percentile}_ms"] = None if None in values else round(statistics.median(values), 3)
    return result


def summarize_audio(runs):
    """Median per-run percentiles and total silence over equal 48 kHz windows."""
    def median(values):
        return None if None in values else round(statistics.median(values), 3)

    silence = [r["audio_window"].get("audioSilenceFrames") for r in runs]
    return dict(rounds=len(runs),
                render_to_codec_p95_ms=median([r["render_to_codec_p95_ms"] for r in runs]),
                audio_buffer_p50_ms=median([r["stages"].get("audio_buffer_ms", {}).get("p50") for r in runs]),
                compositor_audio_error_p95_ms=median([
                    r["stages"].get("compositor_audio_error_ms", {}).get("p95") for r in runs]),
                silence_total_ms=None if None in silence else round(sum(silence) / 48, 3))


def continuity(events, start, end, presentations, surface=None):
    """Include adjacent frames on opposite sides of a ten-second window boundary."""
    def gaps(stamps):
        times = sorted(set(stamps))
        if len(times) < 2:
            return None
        intervals = [b - a for a, b in zip(times, times[1:])]
        return dict(max_ms=round(max(intervals) / 1e6, 3),
                    over_50_ms=sum(v > 50_000_000 for v in intervals))

    draws = [row[1] for e in events if e["type"] == "host_frames" for row in e["rows"]
             if start * 10**9 <= row[1] < end * 10**9]
    result = dict(draw=gaps(draws), present=gaps(presentations))
    # Missing or ambiguous request timestamps can create a false gap in the
    # matched subset. Bound independent SurfaceFlinger samples by the same span.
    if presentations and surface is not None:
        first, last = min(presentations), max(presentations)
        result["surface"] = gaps(t for t in surface if first <= t <= last)
    if "sender" in events[-1]:
        result["sender"] = events[-1]["sender"]
        for field in ("send_queue_ns", "write_ns"):
            values = [e[field] / 1e6 for e in events if e["type"] == "nvenc_timing"
                      and field in e and start * 10**9 <= e["begin_ns"] < end * 10**9]
            if len(values) > 1:
                result[field[:-2] + "ms"] = dict(distribution(values), max=round(max(values), 3))
    if "log_stats" in events[-1]:
        result["log_stats"] = events[-1]["log_stats"]
        result["max_scan_ns"] = events[-1]["max_scan_ns"]
    return result


def validate_sender(events, requested):
    window = events[0].get("send_window")
    if window is None and requested is None:
        return
    if window not in range(4) or requested is not None and window != requested:
        raise ValueError("Unexpected sender window")
    stats = events[-1].get("sender", {})
    frames = [r[1] for e in events if e["type"] == "host_frames" for r in e["rows"]]
    if (not frames or stats.get("errors") != 0 or stats.get("completed") != len(frames)
            or any(a >= b for a, b in zip(frames, frames[1:]))
            or (window and not 1 <= stats.get("peak", 0) <= window)):
        raise ValueError("Sender failed, reordered, lost or exceeded its frame limit")


def validate_log(events, requested):
    actual = events[0].get("log_mode")
    if actual is None and requested is None:
        return  # Legacy captures predate the diagnostic writer.
    if actual not in ("inline", "background") or (requested and actual != requested):
        raise ValueError("Unexpected host log mode")
    stop = events[-1]
    if (stop["type"] != "host_stopped" or stop.get("trace_drops") != 0
            or stop.get("log_stats", {}).get("written_before_stop") != len(events) - 1):
        raise ValueError("Incomplete diagnostic records or feedback drops")


def analyze_session(folder, mode="sync", limit_ms=None):
    events = [json.loads(line) for line in (folder / "events.jsonl").read_bytes().splitlines()]
    starts = [5, 15, 25, 35, 45] if (folder / "sustained").exists() else [5]
    sender = folder / "send-window.txt"
    validate_sender(events, int(sender.read_text()) if sender.exists() else None)
    marker = folder / "log-mode.txt"
    validate_log(events, marker.read_text(encoding="utf8").strip() if marker.exists() else None)
    if (folder / "store-isolated").exists():
        validate_store_trace((folder / "guest-cpu.txt").read_text(encoding="utf8", errors="replace"),
                             starts[-1] + 5)
    if events[-1]["host_monotonic_ns"] < (starts[-1] + 10) * 10**9:
        raise ValueError("Incomplete latency session")
    presentations = set()
    runs = [analyze(folder, mode, events, start, limit_ms, presentations) for start in starts]
    surface = (row[1] for row in json.loads((folder / "surface.json").read_text()))
    runs[0]["session_continuity"] = continuity(events, starts[0], starts[-1] + 10, presentations, surface)
    return runs


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--max-compositor-ms", type=int, help="Per-window limit for primary playout only")
    args = parser.parse_args()
    def collect(mode):
        return [run for p in sorted(args.folder.glob(mode + "-*")) for run in analyze_session(p, mode, args.max_compositor_ms)]
    marker = args.folder / "primary-playout.txt"
    primary = marker.read_text(encoding="utf8").strip() if marker.exists() else "sync"
    if primary != "sync" and primary not in PLAYOUT:
        raise ValueError("Invalid primary playout mode")
    runs, fixed, immediate = (collect(mode) for mode in (primary, "fixed", "immediate"))
    probes = {mode: collect(mode) for mode in ("timed", "now", "decode")}
    if any(probes.values()) and any(len(group) != len(runs) for group in probes.values()):
        raise ValueError("Incomplete presentation comparison")
    all_runs = runs + fixed + immediate + [r for group in probes.values() for r in group]
    variants = {m: group for m in PLAYOUT if m != primary and (group := collect(m))}
    for group in variants.values():
        if len(group) != len(runs):
            raise ValueError("Incomplete playout comparison")
        all_runs.extend(group)
    if fixed and len(fixed) != len(runs):
        raise ValueError("Incomplete audio comparison")
    if immediate and len(immediate) != len(runs):
        raise ValueError("Incomplete video sync comparison")
    if not runs:
        raise ValueError("No latency measurements")
    if len({r["profile"] for r in all_runs if r["mode"] == "coordinated"}) > 1:
        raise ValueError("Cannot pool different coordinated host schedules")
    for controller in ("coupled", "interactive", "coordinated"):
        if len({r["playout_revision"] for r in all_runs if r["mode"] == controller}) > 1:
            raise ValueError(f"Cannot pool {controller} controller revisions")
    if len({r["stages"].get("store_isolated", False) for r in all_runs}) != 1:
        raise ValueError("Cannot pool different Play Store startup conditions")
    if args.baseline and any(r["stages"].get("store_isolated") for r in runs):
        raise ValueError("Store isolation is only for diagnostics")
    if len({r["stages"].get("refresh_probe", False) for r in runs}) != 1:
        raise ValueError("Cannot pool injected refresh probes with ordinary playback")
    if len({r["stages"]["log_mode"] for r in all_runs}) != 1:
        raise ValueError("Cannot pool different host log modes")
    if len({r["decoder_mode"] for r in all_runs}) != 1:
        raise ValueError("Cannot pool decoder modes")
    if args.baseline and runs[0]["decoder_mode"] != "poll":
        raise ValueError("Reference baseline requires polling")
    if len({r["reference_profile"] for r in all_runs}) != 1:
        raise ValueError("Cannot pool different latency profiles")
    result = dict(profile=runs[0]["profile"], decoder_mode=runs[0]["decoder_mode"], rounds=sum(r["start_second"] == 5 for r in runs), windows=len(runs))
    for key in ("render_to_codec_p95_ms", "duplicate_pct", "source_skipped_pct"):
        values = [r[key] for r in runs]
        result[key] = None if None in values else round(statistics.median(values), 3)
    settle = args.folder / "settle-seconds.txt"
    result["settle_seconds"] = int(settle.read_text()) if settle.exists() else 0
    if result["settle_seconds"] and args.baseline:
        raise ValueError("Boot-settled diagnostics cannot be used for baseline acceptance")
    result["max_compositor_ms"] = args.max_compositor_ms
    result["baseline_checked"] = args.baseline is not None
    result["regressions"] = []
    if args.baseline and result["render_to_codec_p95_ms"] is not None:
        result["regressions"] = compare(result, json.loads(args.baseline.read_text(encoding="utf8")))
    if all(r["compositor_fps"] is not None for r in runs):
        result["mean_compositor_fps"] = round(statistics.mean(r["compositor_fps"] for r in runs), 3)
    for run in all_runs:
        label = f"{run['session']} at {run['start_second']}s"
        issues = list(run["coverage_issues"])
        if uses_audio_clock(run["mode"]) and run["audio_scheduled"] < .95 * run["aligned"]:
            issues.append("scheduled under 95% of aligned frames from audio")
        if run["mode"] in PLAYOUT or (variants and run["mode"] == "sync"):
            error_p95 = run["stages"].get("compositor_audio_error_ms", {}).get("p95")
            issues.extend(playout_issues(run["audio_window"], error_p95,
                                         require_startup=run["mode"] == "coordinated" and run["start_second"] == 5))
        if run["mode"] in ("interactive", "coordinated") and run["cadence"]["half_rate_seconds"] is None:
            issues.append("missing display cadence telemetry")
        if run["mode"] in ("interactive", "coordinated") and run["cadence"]["half_rate_seconds"]:
            issues.append("half-rate app VSYNC with healthy decoder")
        if run["mode"] == primary:
            issues.extend(budget_issues(run, args.max_compositor_ms))
        run["acceptance_issues"] = issues
        result["regressions"].extend(f"{label}: {issue}" for issue in issues)
    # One snapshot per session. Do not add the same cumulative counters across windows.
    if len({r["stages"]["send_window"] for r in all_runs}) != 1:
        raise ValueError("Cannot pool different sender windows")
    result["send_window"] = runs[0]["stages"]["send_window"]
    result["log_mode"] = runs[0]["stages"]["log_mode"]
    result["continuity"] = {r["session"]: r.pop("session_continuity") for r in all_runs
                            if "session_continuity" in r}
    result["decoder_sessions"] = {r["session"]: r.pop("decoder_session_totals") for r in all_runs}
    result["runs"] = runs
    result["playout_summary"] = {m: summarize_playout(group, args.max_compositor_ms)
                                 for m, group in {primary: runs, **variants}.items()}
    if variants:
        result["playout"] = variants
    result["immediate"] = immediate
    result["fixed"] = fixed
    if any(probes.values()):
        result["presentation_probes"] = probes
    controls = sorted(args.folder.glob("surface-*"))
    if controls:
        profile = next(p for p in PROFILES.values() if p.name == result["profile"].split("-display")[0])
        result["surface_controls"] = []
        for folder in controls:
            sample = json.loads((folder / "probe.json").read_text())
            rows = json.loads((folder / "surface.json").read_text())
            starts = [5, 15, 25, 35, 45] if (folder / "sustained").exists() else [5]
            for start in starts:
                data = surface_control(sample, rows, profile, start)
                result["surface_controls"].append(dict(session=folder.name, **data))
        if len(result["surface_controls"]) != len(runs):
            raise ValueError("Incomplete SurfaceView control")
    if fixed:
        result["audio_comparison"] = dict(adaptive=summarize_audio(runs), fixed=summarize_audio(fixed))
    (args.folder / "summary.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf8")
    print(result["profile"], "decoder", result["decoder_mode"])
    for control in result.get("surface_controls", []):
        print(f"{control['session']} {control['start_second']}s: posted {control['posted_fps']} fps, "
              f"compositor {control['compositor_fps']} fps")
    for run in all_runs:
        print(f"{run['session']} {run['start_second']}s: host {run['host_frames']}, "
              f"decoded {run['decoded_outputs']}, released {run['released_for_render']}, "
              f"app vsync {run['stages'].get('app_vsync_fps')} fps, "
              f"IDR stalls {run['decoder_gaps']['idr_stalls']}/{run['decoder_gaps']['idr_samples']}, "
              f"{run['aligned']}/{run['expected']} aligned, "
              f"render to MediaCodec P95 {run['render_to_codec_p95_ms']} ms, "
              f"compositor {run['compositor_fps']} fps P95 {run['stages'].get('render_to_compositor_ms', {}).get('p95')} ms, "
              f"AV error P95 {run['stages'].get('compositor_audio_error_ms', {}).get('p95')} ms, "
              f"{run['encoded_mbps']} Mbps, audio scheduled {run['audio_scheduled']}, repeated source IDs {run['source_duplicates']}, skipped {run['source_skipped']}")
    for mode, summary in result["playout_summary"].items():
        print(f"{mode}: {summary}")
    for mode, summary in result.get("audio_comparison", {}).items():
        print(f"{mode}: {summary}")
    if args.baseline and not result["regressions"]:
        print("Latency baseline passed:", args.baseline)
    if result["regressions"]:
        raise SystemExit("Regression: " + ", ".join(result["regressions"]))


if __name__ == "__main__":
    main()

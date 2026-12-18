"""Replay complete Direct delivery cases. Never equate successful process exit with playback."""

import itertools
import json
import statistics
import sys
from pathlib import Path

from analyze_latency import analyze as analyze_window


def analyze(folder):
    events = [
        json.loads(line)
        for line in (folder / "events.jsonl").read_text(encoding="utf8").splitlines()
    ]
    clients = [row["metrics"] for row in events if row["type"] == "client"]
    hosts = [row for row in events if row["type"] == "host"]
    wire, codec = folder.name.split("-")
    requested = codec
    if codec == "fallback":
        codec = "pcm"
    if not clients or not hosts:
        raise ValueError(f"No feedback in {folder}")
    c, h = clients[-1], hosts[-1]
    fences = json.loads((folder / "surface.json").read_text(encoding="utf8"))
    times = sorted({row[1] for row in fences})
    gaps = sorted((y - x) / 1e6 for x, y in itertools.pairwise(times))
    net = h.get("udp", {})
    steady = clients[len(clients) // 3 :]
    cfg = events[0]
    marker = folder / "playout.txt"
    mode = marker.read_text(encoding="utf8").strip() if marker.exists() else "sync"
    if mode not in ("sync", "interactive"):
        raise ValueError(f"Unknown delivery playout mode {mode}")
    window = analyze_window(folder, mode, events, start=5)
    latency = window["stages"].get("render_to_compositor_ms", {})
    audio = window["audio_window"]
    result = {
        "video_codec": cfg["codec"],
        "playout": mode,
        "cadence": window["cadence"],
        "window_hold_ms": window["stages"].get("requested_hold_ms"),
        "window_render_to_decoded_ms": window["stages"].get("render_to_decoded_ms"),
        "window_decode_to_compositor_ms": window["stages"].get("decode_to_compositor_ms"),
        "window_device_underruns": audio.get("audioUnderruns"),
        "window_audio_target_ms": window["stages"].get("render_to_audio_target_ms"),
        "window_fps": window["compositor_fps"],
        "window_app_vsync_fps": window["stages"].get("app_vsync_fps"),
        "window_audio_error_ms": window["stages"].get("compositor_audio_error_ms"),
        "window_source": window["host_frames"],
        "window_decoded": window["decoded_outputs"],
        "window_matched": window["compositor_matches"],
        "window_latency_ms": latency,
        "coverage_issues": window["coverage_issues"],
        "fps": round((len(times) - 1) * 1e9 / (times[-1] - times[0]), 2) if gaps else 0,
        "gap95_ms": round(gaps[int(len(gaps) * 0.95)], 2) if gaps else None,
        "presented": len(times),
        "audio_ms": round(statistics.median(r["audioBufferedMs"] for r in steady), 2),
        "audio_codec": c.get("audioCodec", "pcm"),
        "audio_bytes": h["audio_sent_bytes"],
        "audio_drops": c["audioNetworkDrops"],
        "queue_ms": round(
            statistics.median(r["performance"].get("queueP50Ms", 0) for r in steady), 2
        ),
        "decode_ms": round(
            statistics.median(r["performance"].get("decodeP50Ms", 0) for r in steady), 2
        ),
        "audio_kbps": round(
            (h["audio_sent_bytes"] - hosts[1]["audio_sent_bytes"])
            * 8e6
            / (h["host_monotonic_ns"] - hosts[1]["host_monotonic_ns"]),
            1,
        )
        if len(hosts) > 2
        else None,
        "audio_frames": c["audioPlayedFrames"],
        "audio_underruns": c.get("audioUnderruns"),
        "window_source_underruns": audio.get("audioSourceUnderruns"),
        "window_silence_frames": audio.get("audioSilenceFrames"),
        "window_audio_drops": audio.get("audioNetworkDrops"),
        "window_decoder_queue_ms": window["stages"].get("input_wait_ms"),
        "udp_sent": net.get("sent", 0),
        "udp_received": c["fecPackets"],
        "repaired": c["fecRepaired"],
        "lost_frames": c["fecLostFrames"],
        "keyframes": c["keyframeRequests"],
        "resets": c["decoderResets"],
        "injected": net.get("injected", 0),
        "delayed": net.get("delayed", 0),
        "send_errors": net.get("errors", 0),
    }
    checks = {
        "complete recording": events[-1]["host_monotonic_ns"] >= 15_000_000_000
        and window["compositor_matches"] > 0,
        "transport configuration": cfg["transport"]
        == ("tcp" if wire == "tcp" else "udp")
        and cfg.get("network_test")
        == (wire if wire in ("loss", "burst", "jitter") else None)
        and (wire == "tcp" or cfg["fec_group"] == (0 if wire == "raw" else 8)),
        "UDP traffic": (c["fecPackets"] > 0 and net.get("sent", 0) > 0)
        if wire != "tcp"
        else not c["fecPackets"],
        "payload bitrate": result["audio_kbps"] is not None
        and abs(result["audio_kbps"] / (1536 if codec == "pcm" else 96) - 1) < 0.1,
        "sustained video": len(times) > 150
        and c["rendered"] > steady[max(0, len(steady) - 5)]["rendered"],
        "decoded tone": c["audioPlayedFrames"] > 48000
        and any(r["audioRms"] > 0.001 for r in steady),
        "wire": c["transport"] == ("tcp" if wire == "tcp" else "udp-fec"),
        "codec": result["audio_codec"] == codec and h["audio_codec"] == codec,
        "requested": cfg["audio_codec_requested"]
        == ("opus5" if requested == "fallback" else requested),
        "audio progress": c["audioPlayedFrames"]
        > steady[max(0, len(steady) - 5)]["audioPlayedFrames"]
        and not c.get("audioError"),
        "valid packets": not c["fecMalformed"] and not result["send_errors"],
    }
    if wire == "loss":
        checks["FEC"] = (
            result["injected"] > 0 and result["repaired"] >= result["injected"] * 0.9
        )
    if wire == "burst":
        checks["IDR recovery"] = (
            result["injected"] >= 2
            and result["lost_frames"] > 0
            and result["keyframes"] > 0
            and any(e["type"] == "keyframe_requested" and e["accepted"] for e in events)
            and any(
                r["fecLostFrames"] and r["rendered"] < c["rendered"] for r in steady
            )
        )
    if wire == "raw":
        checks["no parity"] = result["repaired"] == 0
    if wire == "jitter":
        checks["jitter"] = result["delayed"] > 0
    result["failed"] = [name for name, ok in checks.items() if not ok]
    return result


def main(folder):
    results = {}
    for trial in sorted(folder.iterdir()):
        if trial.is_dir():
            results[trial.name] = analyze(trial)
            row = results[trial.name]
            status = ", ".join(row["failed"]) or "PASS"
            print(
                f"{trial.name:14} {status}  5-15s: {row['window_fps']:4.1f} fps  "
                f"audio: {row['audio_kbps']} kbps  repairs: {row['repaired']}  "
                f"lost: {row['lost_frames']}"
            )
            print(f"  {row['playout']}   P95: {row['window_latency_ms'].get('p95')} ms   "
                  f"half-rate: {row['cadence']['half_rate_seconds']} s   "
                  f"underruns: {row['window_device_underruns']}")
            for issue in row["coverage_issues"]:
                print(f"  Coverage warning: {issue}")
    (folder / "summary.json").write_text(json.dumps(results, indent=2))
    return int(not results or any(row["failed"] for row in results.values()))


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1])))

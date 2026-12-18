"""Bounded loopback pressure test. Run via rust-media.ps1 -GpuLoad under the session lock."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time

from analyze_latency import validate_log, validate_sender


def read_frame(stream, sequence):
    kinds = set()
    while True:
        size = int.from_bytes(stream.read(2), "big")
        packet = stream.read(size)
        if not 15 <= size <= 16384 or len(packet) != size:
            raise RuntimeError("Incomplete HEVC packet or disconnected receiver")
        number = int.from_bytes(packet[2:4], "big")
        if sequence is not None and number != sequence:
            raise RuntimeError("Non-contiguous RTP packet sequence")
        sequence = (number + 1) & 65535
        nal = (packet[12] >> 1) & 63
        kinds.add(packet[14] & 63 if nal == 49 else nal)
        if packet[1] & 128:
            return int.from_bytes(packet[4:8], "big"), sequence, kinds


def run(window, folder, asynchronous):
    log = folder / f"send-{window}.jsonl"
    args = [os.environ["SOFALINK_RUST_HOST"], "--device", "127.0.0.1", "--test-pattern",
            "--benchmark-scene", "--benchmark-hevc", "--hevc-refresh-headers", "--hevc-wide-rtp",
            "--no-audio", "--fps", "60", "--width", "3840", "--height", "2160", "--gop-size", "60",
            "--bitrate", "40000", "--seconds", "10", "--control-stdin", "--quiet", "--diagnostics",
            "--log", log]
    args.extend(["--send-window", str(window)])
    env = os.environ.copy()
    env.pop("SOFALINK_NVENC_PRESET_PASSES", None)
    env["SOFALINK_NVENC_ASYNC"] = "1" if asynchronous else "0"
    arrivals = []
    pauses = []
    with subprocess.Popen(args, env=env, stdin=subprocess.PIPE) as host:
        try:
            deadline = time.monotonic() + 8
            while not log.exists() or b'"host_ready"' not in log.read_bytes():
                if time.monotonic() > deadline or host.poll() is not None:
                    raise RuntimeError("Direct failed to start")
                time.sleep(.01)
            with socket.socket() as sock:
                sock.settimeout(3)
                sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 32768)
                sock.connect(("127.0.0.1", 5004))
                with sock.makefile("rb") as stream:
                    seq = None
                    for i in range(190):
                        stamp, seq, kinds = read_frame(stream, seq)
                        if not i and not ({32, 33, 34} <= kinds and kinds & {19, 20}):
                            raise RuntimeError("No clean first IDR")
                        arrivals.append((stamp, time.perf_counter_ns()))
                        if i in (39, 89, 139):
                            time.sleep(.185)
                            pauses.append((i, time.perf_counter_ns()))
                    # Keep the socket open while the last outstanding writes drain.
                    host.communicate(b"stop\n", timeout=6)
        finally:
            if host.poll() is None:
                host.kill()
    if host.returncode:
        raise RuntimeError("Direct failed")
    events = [json.loads(line) for line in log.read_bytes().splitlines()]
    validate_sender(events, window)
    validate_log(events, "background")
    if events[0]["nvenc_async"] != asynchronous:
        raise RuntimeError("Unexpected NVENC mode")
    draws = {r[0]: r[1] for e in events if e["type"] == "host_frames" for r in e["rows"]}
    writes = [e["write_ns"] for e in events if e["type"] == "nvenc_timing" and "write_ns" in e]
    # Subtract the fastest initial draw-to-reader interval so only excess lag remains.
    floor = min(t - draws[s] for s, t in arrivals[5:35])
    catches = []
    for i, resumed in pauses:
        fresh = next((t for s, t in arrivals[i+1:i+41] if t - draws[s] - floor <= 16_666_667), None)
        if fresh is None:
            raise RuntimeError("No fresh frame within 40 frames after the pause")
        catches.append(round((fresh - resumed) / 1e6, 2))
    stamps = [draws[s] for s, _ in arrivals]
    stats = events[-1]["sender"]
    if stats["errors"] or any(b <= a for a, b in zip(stamps, stamps[1:])):
        raise RuntimeError("Transport failed or delivered out of order")
    result = dict(window=window, loop_gap_ms=round(stats["max_loop_ns"]/1e6, 2),
                  skipped=stats["skipped"], peak=stats["peak"],
                  missing_source_slots=(arrivals[-1][0] - arrivals[0][0]) // 1500 + 1 - len(arrivals),
                  max_queue_ms=round(max(e["send_queue_ns"] for e in events if e["type"] == "nvenc_timing")/1e6, 2),
                  max_write_ms=round(max(writes)/1e6, 2),
                  draw_gap_ms=round(max(b-a for a,b in zip(stamps, stamps[1:]))/1e6, 2),
                  resume_ms=catches)
    print(result, flush=True)
    if result["max_write_ms"] < 50:
        raise RuntimeError("Slow receiver did not exercise TCP backpressure")
    if window:
        if not stats["skipped"] or stats["max_loop_ns"] >= 50_000_000:
            raise RuntimeError("Sender failed to isolate the congested socket")
    elif result["draw_gap_ms"] < 50:
        raise RuntimeError("Inline reference did not reproduce a stall")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--rounds", type=int, choices=range(1, 6), default=2)
    parser.add_argument("--async-nvenc", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    results = []
    for i in range(args.rounds):
        with tempfile.TemporaryDirectory() as tmp:
            for window in (range(4) if i % 2 == 0 else reversed(range(4))):
                results.append(run(window, Path(tmp), args.async_nvenc))
    if args.output:
        args.output.write_text(json.dumps(dict(async_nvenc=args.async_nvenc, results=results), indent=2)
                               + "\n", encoding="utf8")

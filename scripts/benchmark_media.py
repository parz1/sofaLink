"""One Windows media child, fixed synthetic or recorded input, real TCP receivers. See benchmark-media.ps1."""
import argparse
import ctypes as ct
import json
import os
from pathlib import Path
import socket
import statistics
import struct
import subprocess
import threading
import time
import uuid

BACKENDS = ("python", "rust", "direct", "direct-async", "direct-preset", "direct-preset-async")
CLOCK = time.perf_counter
ROOT = Path(__file__).resolve().parents[1]


def usage(pid):
    # PROCESS_MEMORY_COUNTERS contains two DWORDs followed by eight SIZE_T values.
    class Counters(ct.Structure):
        _fields_ = [("size", ct.c_uint32), ("faults", ct.c_uint32), ("values", ct.c_size_t * 8)]

    win = ct.WinDLL("kernel32", use_last_error=True)
    win.OpenProcess.restype = ct.c_void_p
    handle = ct.c_void_p(win.OpenProcess(0x0410, False, pid))
    if not handle.value:
        raise ct.WinError(ct.get_last_error())
    try:
        counters = Counters(ct.sizeof(Counters))
        times = [ct.c_uint64() for _ in range(4)]
        if not win.GetProcessTimes(handle, *(ct.byref(v) for v in times)):
            raise ct.WinError(ct.get_last_error())
        if not win.K32GetProcessMemoryInfo(handle, ct.byref(counters), counters.size):
            raise ct.WinError(ct.get_last_error())
        return (times[2].value + times[3].value) / 1e7, counters.values[1] / 2**20
    finally:
        win.CloseHandle(handle)


def receive(port, samples, failures, stop):
    try:
        with socket.create_connection(("127.0.0.1", port), 3) as sock, sock.makefile("rb") as stream:
            frame_bytes = 0
            while not stop.is_set():
                if port == 5004:
                    size, = struct.unpack(">H", stream.read(2))
                    packet = stream.read(size)
                    if not 12 <= size <= 1200 or len(packet) != size or packet[1] & 127 != 96:
                        raise ValueError("Bad RTP packet")
                    frame_bytes += size + 2
                    if packet[1] & 128:
                        samples.append((CLOCK(), frame_bytes, int.from_bytes(packet[4:8], 'big')))
                        frame_bytes = 0
                else:
                    magic, size, _, _ = struct.unpack(">4sIQq", stream.read(24))
                    if magic != b"LHPA" or not 0 < size <= 65536 or len(stream.read(size)) != size:
                        raise ValueError("Bad PCM packet")
                    samples.append(CLOCK())
    except Exception as exc:
        if not stop.is_set():
            failures.append(exc)


def p95(values):
    return round(statistics.quantiles(values, n=100, method="inclusive")[94], 3)


def skipped_slots(stamps):
    # Direct sends frames on a 90 kHz clock at 60 Hz, no timestamp offset.
    # The bounded benchmark is much shorter than the RTP wrap interval.
    gaps = [b - a for a, b in zip(stamps, stamps[1:])]
    if any(delta < 1500 or delta % 1500 for delta in gaps):
        raise ValueError("Unexpected RTP frame timestamps for Direct at 60 fps")
    return sum(delta // 1500 - 1 for delta in gaps)


def measure(args, gpu=None):
    path = args.out / (args.backend + "-" + uuid.uuid4().hex + ".jsonl")
    command = ([args.python, "-u", str(ROOT / "experiments/stream/host.py")]
               if args.backend == "python" else [os.environ["SOFALINK_RUST_HOST"]])
    command += ["--device", "127.0.0.1", "--test-pattern", "--test-tone",
                "--width", "1920", "--height", "1080", "--fps", "60", "--bitrate", "20000",
                "--encoder-profile", "high", "--gop-size", "60", "--encoder-preset", "p4",
                "--diagnostics", "--quiet", "--control-stdin", "--log", str(path)]
    if gpu is not None:
        command.append("--benchmark-scene")
    else:
        command += ["--benchmark-nv12", str(args.clip)] if args.clip else ["--benchmark-black"]
    env = os.environ.copy()
    env.pop("SOFALINK_NVENC_ASYNC", None)
    env.pop("SOFALINK_NVENC_PRESET_PASSES", None)
    if "-preset" in args.backend:
        command.append("--nvenc-preset-passes")
    if args.backend.endswith("-async"):
        command.append("--nvenc-async")
    frames, audio, failures, workers = [], [], [], []
    stop = threading.Event()
    launch = CLOCK()
    with subprocess.Popen(command, stdin=subprocess.PIPE, env=env) as child:
        def check():
            if failures:
                raise failures[0]
            if child.poll() is not None:
                raise RuntimeError(f"Media host exited early. Inspect {path}")
        try:
            while not path.exists() or b'"host_ready"' not in path.read_bytes():
                check()
                if CLOCK() - launch > 20:
                    raise TimeoutError(f"No host_ready in {path}")
                time.sleep(.005)
            ready = CLOCK()
            for port, samples in ((5004, frames), (5006, audio)):
                worker = threading.Thread(target=receive, args=(port, samples, failures, stop), daemon=True)
                workers.append(worker)
                worker.start()
            if gpu is None:
                time.sleep(2)
            else:
                for _ in range(15):
                    time.sleep(.2)
                    gpu.temperature()
            check()
            if not frames or not audio:
                raise RuntimeError("No video or audio in warm-up")
            cpu, _ = usage(child.pid)
            started = CLOCK()
            memory = []
            while CLOCK() - started < args.seconds:
                check()
                time.sleep(.2)
                latest, rss = usage(child.pid)
                memory.append(rss)
                if gpu is not None:
                    gpu.sample()
            ended = CLOCK()
            check()
        finally:
            stop.set()
            try:
                if child.poll() is None:
                    child.communicate(b"stop\n", timeout=6)
            finally:
                if child.poll() is None:
                    child.kill()
                for worker in workers:
                    worker.join(4)
    events = [json.loads(line) for line in path.read_bytes().splitlines()]
    if (child.returncode or events[-1]["type"] != "host_stopped"
            or events[0].get("backend", "python") != args.backend.split("-")[0]
            or events[0].get("nvenc_async", False) != args.backend.endswith("-async")
            or bool(args.clip) != (events[0].get("benchmark_clip", False) or "rawvideoparse" in events[0]["pipeline"])):
        raise RuntimeError(f"Wrong backend or unclean shutdown. Inspect {path}")
    rows = [row for e in events if e["type"] == "host_frames" for row in e["rows"]]
    # Align window by host clock relative to readiness. Python and Rust have different epochs.
    epoch = next(e["host_monotonic_ns"] for e in events if e["type"] == "host_ready")
    encode = [(row[3]-row[2])/1e6 for row in rows
              if started <= ready + (row[2]-epoch)/1e9 < ended]
    received = [(t, size, stamp) for t, size, stamp in frames if started <= t < ended]
    video = [t for t, _, _ in received]
    pcm = [t for t in audio if started <= t < ended]
    if min(len(encode), len(video), len(pcm)) < 2:
        raise ValueError(f"Missing post-warmup data in {path}")
    result = dict(backend=args.backend, log=path.name, seconds=round(ended-started, 3),
                  ready_ms=round((ready-launch)*1000), first_rtp_ms=round((frames[0][0]-launch)*1000),
                  cpu_one_core_pct=round(100*(latest-cpu)/(ended-started), 2),
                  working_set_mib=round(statistics.median(memory), 1),
                  wire_mbps=round(sum(size for _, size, _ in received)*8/1e6/(ended-started), 3),
                  fps=round(len(video)/(ended-started), 2), traced_frames=len(encode),
                  encoder_p50_ms=round(statistics.median(encode), 3), encoder_p95_ms=p95(encode),
                  frame_gap_p95_ms=p95([(b-a)*1000 for a, b in zip(video, video[1:])]),
                  audio_gap_p95_ms=p95([(b-a)*1000 for a, b in zip(pcm, pcm[1:])]))
    if args.backend.startswith("direct"):
        stages = [e for e in events if e["type"] == "nvenc_timing"
                  and started <= ready + (e["begin_ns"]-epoch)/1e9 < ended]
        if len(stages) != len(encode):
            raise RuntimeError("Incomplete NVENC timing records")
        for key in ("prepare", "map", "submit", "wait", "dispatch", "lock", "copy", "unlock", "unmap",
                    "packetize", "write"):
            values = [row[key+"_ns"]/1e6 for row in stages]
            result[key+"_p50_ms"] = round(statistics.median(values), 4)
            result[key+"_p95_ms"] = p95(values)
        result["max_in_flight"] = max(row["in_flight"] for row in stages)
        result["multi_pass"] = events[0]["nvenc_multipass"]
        if "-preset" not in args.backend and result["multi_pass"] != 0:
            raise RuntimeError("Direct single-pass mode not applied")
    if gpu is not None:
        if events[0].get("scene_adapter") != gpu.adapter:
            raise RuntimeError("Renderer and NVENC must use the same D3D11 adapter")
        stamps = [stamp for _, _, stamp in received]
        if result["wire_mbps"] < 1:
            raise RuntimeError("Scene is unexpectedly empty")
        result.update(gpu.metrics(path), skipped_slots=skipped_slots(stamps),
                      received_frames=len(received), overlap_frames=sum(r["in_flight"] > 1 for r in stages),
                      encoder_p99_ms=round(statistics.quantiles(encode, n=100, method="inclusive")[98], 3),
                      over_budget=sum(ms > 1000 / 60 for ms in encode),
                      render_to_encoded_p95_ms=p95([(r["prepare_ns"] + r["total_ns"]) / 1e6 for r in stages]))
    with (args.out / "results.jsonl").open("a", encoding="utf-8") as file:
        print(json.dumps(result), file=file)
    print(json.dumps(result), flush=True)
    return result


def summarize(folder, cases, rounds):
    rows = list(map(json.loads, (folder / "results.jsonl").read_text(encoding="utf-8").splitlines()))
    summary = {}
    if not cases or not rounds or len(rows) != rounds * len(cases):
        raise ValueError("Incomplete media benchmark")
    for backend in cases:
        runs = [row for row in rows if row["backend"] == backend]
        if len(runs) != rounds:
            raise ValueError("Incomplete media benchmark")
        summary[backend] = {"runs": len(runs), **{
            key: round(statistics.median(row[key] for row in runs), 3)
            for key in runs[0] if key not in ("backend", "log")
        }}
    output = json.dumps(summary, indent=2)
    (folder / "medians.json").write_text(output + "\n", encoding="utf-8")
    print(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("backend", choices=(*BACKENDS, "summary"))
    parser.add_argument("--cases", nargs="+", choices=BACKENDS)
    parser.add_argument("--rounds", type=int)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--seconds", type=int, default=15)
    parser.add_argument("--python")
    parser.add_argument("--clip", type=Path)
    options = parser.parse_args()
    if options.backend == "summary":
        summarize(options.out, options.cases, options.rounds)
    else:
        measure(options)

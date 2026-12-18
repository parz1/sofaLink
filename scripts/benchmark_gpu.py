"""Run the offscreen D3D11 + NVENC matrix under the SofaLink session lock."""
import argparse
import ctypes as ct
import json
import os
from pathlib import Path
import statistics
import subprocess
import time

from benchmark_media import measure


def check(status):
    if status:
        raise RuntimeError(f"NVML returned error {status}")


class Monitor:
    def __init__(self, nvml, duty, iteration):
        self.nvml, self.duty, self.iteration = nvml, duty, iteration
        self.adapter = None
        self.device = ct.c_void_p()
        count = ct.c_uint()
        check(nvml.nvmlDeviceGetCount_v2(ct.byref(count)))
        if count.value != 1:
            raise RuntimeError("This benchmark expects exactly one NVIDIA GPU for unambiguous telemetry")
        check(nvml.nvmlDeviceGetHandleByIndex_v2(0, ct.byref(self.device)))
        # Use the board's maximum operating temperature, with one degree of headroom.
        limit = ct.c_uint()
        check(nvml.nvmlDeviceGetTemperatureThreshold(self.device, 3, ct.byref(limit)))  # GPU_MAX
        self.cutoff = limit.value - 1
        self.samples = []
        self.temperature()

    def temperature(self):
        temp = ct.c_uint()
        check(self.nvml.nvmlDeviceGetTemperature(self.device, 0, ct.byref(temp)))
        if temp.value >= self.cutoff:
            raise RuntimeError(f"GPU reached {temp.value} C, stopping at {self.cutoff} C")
        return temp.value

    def sample(self):
        usage = (ct.c_uint * 2)()
        enc, period, clock = [ct.c_uint() for _ in range(3)]
        check(self.nvml.nvmlDeviceGetUtilizationRates(self.device, ct.byref(usage)))
        check(self.nvml.nvmlDeviceGetEncoderUtilization(self.device, ct.byref(enc), ct.byref(period)))
        check(self.nvml.nvmlDeviceGetClockInfo(self.device, 0, ct.byref(clock)))
        self.samples.append(dict(time=time.monotonic(), gpu_pct=usage[0], memory_pct=usage[1],
                                 encoder_pct=enc.value, graphics_mhz=clock.value, temp_c=self.temperature()))

    def metrics(self, path):
        path.with_suffix(".gpu.json").write_text(json.dumps(self.samples, indent=2), encoding="utf8")
        if not self.samples:
            raise ValueError("No GPU telemetry")
        means = {key: round(statistics.mean(sample[key] for sample in self.samples), 2)
                 for key in ("gpu_pct", "encoder_pct", "graphics_mhz")}
        return dict(means, duty=self.duty, iteration=self.iteration, samples=len(self.samples),
                    peak_temp_c=max(sample["temp_c"] for sample in self.samples))


def trial(args, nvml, duty, iteration):
    monitor = Monitor(nvml, duty, iteration)
    binary = Path(os.environ["SOFALINK_RUST_HOST"]).with_name("sofalink-gpu-load.exe")
    cmd = [binary, "--control-stdin", "--seconds", str(args.seconds + 45), "--duty", str(duty)]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as load:
        try:
            ready = json.loads(load.stdout.readline())
            if ready["type"] != "ready" or ready["duty"] != duty:
                raise RuntimeError("GPU load process did not start")
            monitor.adapter = ready["adapter"]
            result = measure(args, gpu=monitor)
            if load.poll() is not None:
                raise RuntimeError("GPU load exited during measurement")
        finally:
            try:
                output, _ = load.communicate(b"stop\n", timeout=6)
            except subprocess.TimeoutExpired:
                load.kill()
                raise
    final = json.loads(output)
    if load.returncode or final["type"] != "stopped" or (duty > 0 and final["draws"] == 0):
        raise RuntimeError("GPU load process did not exit cleanly")
    return result


def summarize(rows, duties, rounds):
    summary = []
    keys = ("gpu_pct", "encoder_pct", "graphics_mhz", "fps", "encoder_p50_ms", "encoder_p95_ms",
            "encoder_p99_ms", "render_to_encoded_p95_ms", "frame_gap_p95_ms", "wire_mbps",
            "working_set_mib", "cpu_one_core_pct")
    for duty in duties:
        for backend in ("direct", "direct-async"):
            runs = [r for r in rows if r["duty"] == duty and r["backend"] == backend]
            if sorted(r["iteration"] for r in runs) != list(range(1, rounds + 1)):
                raise ValueError("Incomplete GPU comparison")
            row = dict(duty=duty, backend=backend, runs=rounds)
            row.update({k: round(statistics.median(r[k] for r in runs), 3) for k in keys})
            for k in ("skipped_slots", "received_frames", "over_budget", "overlap_frames"):
                row[k] = sum(r[k] for r in runs)
            row["peak_temp_c"] = max(r["peak_temp_c"] for r in runs)
            summary.append(row)
    return summary


def report(folder, summary):
    template = Path(__file__).with_name("gpu-report.html").read_text(encoding="utf8")
    payload = json.dumps(summary, allow_nan=False).replace("<", "\\u003c")
    (folder / "report.html").write_text(template.replace("__GPU_RESULTS__", payload), encoding="utf8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--seconds", type=int, required=True)
    parser.add_argument("--rounds", type=int, required=True)
    parser.add_argument("--duties", type=int, nargs="+", required=True)
    args = parser.parse_args()
    args.clip = None
    # Restrict the driver DLL search to System32.
    nvml = ct.WinDLL("nvml.dll", winmode=0x800)
    check(nvml.nvmlInit_v2())
    rows = []
    try:
        for iteration in range(args.rounds):
            order = args.duties if iteration % 2 == 0 else reversed(args.duties)
            for duty in order:
                pair = ("direct", "direct-async")
                if (iteration + args.duties.index(duty)) % 2:
                    pair = pair[::-1]
                for args.backend in pair:
                    rows.append(trial(args, nvml, duty, iteration + 1))
    finally:
        check(nvml.nvmlShutdown())
    summary = summarize(rows, args.duties, args.rounds)
    report(args.out, summary)
    (args.out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()

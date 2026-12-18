"""Launch a bounded, loopback-only capture after check-avd verifies the disposable AVD."""
import argparse
from contextlib import contextmanager
import json
import os
import shlex
from pathlib import Path
import subprocess
import time
import uuid

from latency_profiles import PLAYOUT, PROFILES, audio_selection, presentation_mode, uses_audio_clock

PACKAGE = "dev.livingroom.streamlab"


def surface_layers(names, package=PACKAGE):
    # API 36 wraps the layer name (including #id) in a debug description.
    result = set()
    for raw in names:
        name = raw.strip()
        if name.startswith("RequestedLayerState{"):
            name = name.split("{", 1)[1].split(" parentId=", 1)[0].rstrip("}")
        if package in name and "SurfaceView" in name and not name.startswith("Background for "):
            result.add(name)
    return result


class SurfaceTrace:
    def __init__(self, adb, package=PACKAGE):
        self.package = package
        self.adb = adb
        self.counts = {}
        self.fences = set()

    def poll(self):
        if not self.counts:
            names = self.adb("dumpsys", "SurfaceFlinger", "--list").splitlines()
            self.counts = dict.fromkeys(surface_layers(names, self.package), 0)
        for layer in self.counts:
            lines = self.adb("dumpsys", "SurfaceFlinger", "--latency", shlex.quote(layer))
            self.counts[layer] = len(lines.splitlines())
            for line in lines.splitlines():
                cols = line.split()
                if len(cols) == 3 and all(v.isdigit() for v in cols):
                    entry = tuple(map(int, cols))
                    if 0 < min(entry) and max(entry) < 2**63 - 1:
                        self.fences.add(entry)

    def save(self, folder):
        (folder / "layers.json").write_text(json.dumps(self.counts, indent=2), encoding="utf8")
        (folder / "surface.json").write_text(json.dumps(sorted(self.fences)), encoding="utf8")
        print(f"Captured {len(self.fences)} SurfaceFlinger records in {folder.name}")


def surface_probe(args, adb, seconds):
    trace = SurfaceTrace(adb)
    profile = PROFILES[args.profile]
    try:
        result = adb("am", "start", "-W", "-n", PACKAGE + "/.SurfaceProbeActivity",
                     "--ez", "sustained", str(args.sustained).lower(),
                     "--ei", "width", str(profile.width), "--ei", "height", str(profile.height))
        if "Status: ok" not in result:
            raise RuntimeError("SurfaceView control failed to launch")
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            time.sleep(.8)
            trace.poll()
        sample = adb("run-as", PACKAGE, "cat", "files/surface-probe.json")
        (args.output / "probe.json").write_text(sample, encoding="utf8")
        trace.save(args.output)
    finally:
        adb("am", "force-stop", PACKAGE)


@contextmanager
def guest_cpu_trace(args, seconds):
    """Optional disposable guest only. No command arguments or host process data."""
    if not args.trace_cpu:
        yield
        return
    command = [args.adb, "-s", args.serial, "shell", "cat /proc/uptime && "
               f"top -b -d 1 -n {seconds} -m 10 -o PID,%CPU,NAME -s 2"]
    with (args.output / "guest-cpu.txt").open("wb") as output:
        with subprocess.Popen(command, stdout=output) as sampler:
            try:
                yield
                if sampler.poll() not in (None, 0):
                    raise RuntimeError("Guest CPU sampling failed")
            finally:
                if sampler.poll() is None:
                    sampler.terminate()


def run(args):
    def adb(*command):
        return subprocess.check_output([args.adb, "-s", args.serial, "shell", *command],
                                       timeout=12, encoding="utf-8", errors="replace")

    profile = PROFILES[args.profile]
    seconds = 59 if args.sustained else 19
    if args.sustained:
        (args.output / "sustained").write_text("5 x 10 s windows", encoding="utf8")
    if args.mode == "surface":
        return surface_probe(args, adb, seconds)
    hevc = profile.codec == "hevc"
    decoder = "c2.goldfish.hevc.decoder" if hevc else "c2.goldfish.h264.decoder"
    fps = str(profile.fps)
    width, height = str(profile.width), str(profile.height)
    session = uuid.uuid4().hex
    (args.output / "decoder-mode.txt").write_text(args.decoder_mode, encoding="utf8")
    if args.probe_refresh:
        (args.output / "refresh-probe").write_text("6", encoding="utf8")
    log = args.output / "events.jsonl"
    if log.exists():
        raise FileExistsError(log)
    env = os.environ.copy()
    env.pop("SOFALINK_NVENC_ASYNC", None)
    env.pop("SOFALINK_NVENC_PRESET_PASSES", None)
    command = [args.host, "--device", "127.0.0.1", profile.source, "--test-pattern",
               "--test-tone", "--diagnostics", "--session-id", session, "--width", width,
               "--height", height, "--fps", fps, "--bitrate", str(profile.kbps), "--gop-size", fps,
               "--encoder-profile", "baseline", "--color-profile", "goldfish-compat",
               "--seconds", str(seconds), "--quiet", "--control-stdin", "--log", log]
    if args.send_window is not None:
        (args.output / "send-window.txt").write_text(str(args.send_window), encoding="utf8")
        command.extend(["--send-window", str(args.send_window)])
    (args.output / "log-mode.txt").write_text(args.log_mode, encoding="utf8")
    if args.log_mode == "inline":
        command.append("--sync-log")
    if args.delivery != "tcp":
        command.extend(["--transport", "udp", "--fec-group", "0" if args.delivery == "raw" else "8"])
        if args.delivery in ("jitter", "loss", "burst"):
            command.extend(["--network-test", args.delivery])
    if args.audio_codec != "pcm":
        command.extend(["--audio-codec", "opus5" if args.audio_codec == "fallback" else args.audio_codec])
    if hevc:
        command.append("--benchmark-hevc")
    if profile.refresh_headers:
        command.append("--hevc-refresh-headers")
    if args.mode == "coordinated":
        (args.output / "phase-bridge.txt").write_text("3", encoding="utf8")
        (args.output / "phase-policy.txt").write_text(args.phase_policy, encoding="utf8")
        command.append("--phase-lock")
    if profile.wide_rtp:
        command.append("--hevc-wide-rtp")
    with guest_cpu_trace(args, seconds), subprocess.Popen(command, env=env, stdin=subprocess.PIPE) as host:
        try:
            deadline = time.monotonic() + 12
            while not log.exists() or b'"host_ready"' not in log.read_bytes():
                if host.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("No desktop frame ready")
                time.sleep(.05)
            result = adb("am", "start", "-W", "-n", PACKAGE + "/.MainActivity",
                         "--es", "host", "10.0.2.2", "--es", "transport", "tcp" if args.delivery == "tcp" else "udp-fec",
                         "--ez", "allowOpus", str(args.audio_codec in ("opus5", "opus10")).lower(),
                         "--es", "audioBackend", audio_selection(args.mode),
                         "--es", "presentationMode", presentation_mode(args.mode),
                         "--ez", "audioPhase", str(args.mode == "coordinated" and args.phase_policy == "audio").lower(),
                         "--ez", "phaseLock", str(args.mode == "coordinated").lower(),
                         "--es", "deviceMode", "emulator", "--ez", "syncVideo", str(uses_audio_clock(args.mode)).lower(),
                         "--ez", "probeRefresh", str(args.probe_refresh).lower(),
                         "--ez", "diagnostics", "true", "--ei", "videoQueueFrames", "16",
                         "--es", "decoderMode", args.decoder_mode, "--es", "videoCodec", profile.codec, "--es", "decoder", decoder, "--ez", "textureVideo", "false",
                         "--ei", "videoWidth", width, "--ei", "videoHeight", height,
                         "--ei", "videoFps", fps, "--ei", "audioRate", "48000",
                         "--ez", "hideStats", str(profile.fps == 60).lower(),
                         "--es", "sessionId", session)
            if "Status: ok" not in result:
                raise RuntimeError("TV playback activity failed to launch")
            # Optional independent confirmation of compositor timestamps. Some
            # emulator images expose no present fences. Never synthesize one.
            deadline = time.monotonic() + seconds + 7
            trace = SurfaceTrace(adb)
            while host.poll() is None:
                if time.monotonic() > deadline:
                    raise TimeoutError("Latency session did not stop")
                try:
                    host.wait(timeout=0.8 if profile.fps == 60 else 1.5)
                    break
                except subprocess.TimeoutExpired:
                    pass
                trace.poll()
            if host.returncode:
                raise RuntimeError(f"Direct exited with {host.returncode}")
            trace.save(args.output)
        finally:
            if host.poll() is None:
                try:
                    host.communicate(b"stop\n", timeout=6)
                except subprocess.TimeoutExpired:
                    host.kill()
            adb("am", "force-stop", PACKAGE)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--phase-policy", choices=("fixed", "audio"), default="fixed")
    parser.add_argument("--send-window", type=int, choices=range(4))
    parser.add_argument("--log-mode", choices=("inline", "background"), default="background")
    parser.add_argument("--delivery", choices=("tcp", "udp", "raw", "loss", "burst", "jitter"), default="tcp")
    parser.add_argument("--audio-codec", choices=("pcm", "opus5", "opus10", "fallback"), default="pcm")
    parser.add_argument("--profile", type=str.lower, choices=PROFILES, default="4k")
    parser.add_argument("--decoder-mode", choices=("poll", "async", "deadline", "adaptive"), default="poll")
    parser.add_argument("--trace-cpu", action="store_true")
    parser.add_argument("--probe-refresh", action="store_true")
    parser.add_argument("--sustained", action="store_true")
    parser.add_argument("--mode", choices=["sync", "immediate", "fixed", "decode", "now", "timed", "surface", *PLAYOUT], required=True)
    parser.add_argument("--adb", required=True)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--host", required=True)
    parser.add_argument("--output", type=Path, required=True)
    run(parser.parse_args())

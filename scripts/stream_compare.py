"""Isolated Windows desktop comparison. The disposable TV is owned by check-avd.ps1."""

import argparse
import base64
import ctypes
import http.client
import itertools
import json
import math
import os
import re
import secrets
import ssl
import subprocess
import sys
import tempfile
import time
import uuid
import xml.etree.ElementTree as ET
import zipfile
from contextlib import contextmanager, nullcontext
from pathlib import Path

from run_latency import PACKAGE, SurfaceTrace

PORT = 48989
NAME = "SofaLinkBench"
CONF = f"""sunshine_name = {NAME}
bind_address = 127.0.0.1
port = {PORT}
origin_web_ui_allowed = pc
upnp = disabled
system_tray = disabled
dd_configuration_option = disabled
stream_audio = disabled
install_steam_audio_drivers = disabled
keyboard = disabled
mouse = disabled
controller = disabled
encoder = nvenc
hevc_mode = 1
av1_mode = 1
nvenc_opengl_vulkan_on_dxgi = disabled
nvenc_latency_over_power = disabled
"""


def api(root, key, endpoint, payload=None):
    context = ssl.create_default_context(
        cafile=str(root / "config/credentials/cacert.pem")
    )
    context.check_hostname = False
    headers = {
        "Authorization": "Basic " + base64.b64encode(("lab:" + key).encode()).decode()
    }
    if payload is not None:
        headers.update(
            {
                "X-CSRF-Token": api(root, key, "csrf-token")["csrf_token"],
                "Content-Type": "application/json",
                "Origin": f"https://127.0.0.1:{PORT + 1}",
            }
        )
    conn = http.client.HTTPSConnection(
        "127.0.0.1", PORT + 1, context=context, timeout=30
    )
    try:
        conn.request(
            "GET" if payload is None else "POST",
            "/api/" + endpoint,
            None if payload is None else json.dumps(payload),
            headers,
        )
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError(f"Sunshine {endpoint} returned {response.status}")
        return json.loads(response.read())
    finally:
        conn.close()


class TV:
    def __init__(self, adb, serial):
        self.adb = [adb, "-s", serial]

    def shell(self, *cmd):
        return subprocess.check_output(
            [*self.adb, "shell", *map(str, cmd)],
            timeout=12,
            encoding="utf8",
            errors="replace",
        )

    def ui(self):
        data = self.shell(
            "uiautomator dump /sdcard/bench.xml >/dev/null && cat /sdcard/bench.xml"
        )
        return list(ET.fromstring(data).iter("node"))

    def tap(self, node):
        x, y, r, b = map(int, re.findall(r"\d+", node.get("bounds")))
        self.shell("input", "tap", (x + r) // 2, (y + b) // 2)

    def pair(self, root, key):
        nodes = self.ui()
        self.tap(next(n for n in nodes if n.get("text") == NAME))
        # Moonlight can display the code before Sunshine registers the request.
        # Wait for both sides. Never log the code or submit it to an ambiguous peer.
        match = None
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            time.sleep(0.3)
            if not match:
                message = " ".join(n.get("text") for n in self.ui())
                match = re.search(r"\b[0-9]{4}\b", message)
            pairs = api(root, key, "pin")["pairings"]
            if pairs and (len(pairs) != 1 or pairs[0]["address"] != "127.0.0.1"):
                raise RuntimeError("Unexpected pairing peer")
            if pairs and match:
                break
        else:
            raise RuntimeError(
                f"Pairing timed out (code visible={bool(match)}, pending={len(pairs)})"
            )
        result = api(
            root,
            key,
            "pin",
            {"pin": match[0], "pairing_id": pairs[0]["id"], "name": NAME},
        )
        if not result["status"]:
            raise RuntimeError("Pairing failed")


def read_marker(levels):
    if len(levels) != 40 or any(80 < v < 175 for v in levels):
        return None
    word = sum((v >= 175) << i for i, v in enumerate(levels))
    value = (word >> 8) & 65535
    if word & 255 != 0xA5 or (word >> 24) ^ value != 65535:
        return None
    return value


def sample_bounds(render, before, after):
    if after < render or after < before:
        return None
    return [max(0, before - render) / 1e6, (after - render) / 1e6]


def frame_gaps(presentations):
    times = sorted(set(presentations))
    return [(b - a) / 1e6 for a, b in itertools.pairwise(times)]


def qpc():
    value = ctypes.c_longlong()
    ctypes.windll.kernel32.QueryPerformanceCounter(ctypes.byref(value))
    return value.value


def connect(pid):
    import emulator_controller_pb2 as pb
    import emulator_controller_pb2_grpc as rpc
    import grpc

    ini = Path(os.environ["LOCALAPPDATA"]) / f"Temp/avd/running/pid_{pid}.ini"
    config = dict(
        line.split("=", 1) for line in ini.read_text().splitlines() if "=" in line
    )
    if config["grpc.port"] != "8594" or not config["grpc.token"]:
        raise RuntimeError("Missing authenticated emulator endpoint")
    channel = grpc.insecure_channel("127.0.0.1:8594")
    stub = rpc.EmulatorControllerStub(channel)
    auth = [("authorization", "Bearer " + config["grpc.token"])]
    request = pb.ImageFormat(format=pb.ImageFormat.RGBA8888, width=640, height=360)
    return lambda: stub.getScreenshot(request, metadata=auth, timeout=3)


def sample(snap):
    before = qpc()
    frame = snap()
    after = qpc()
    w, h = frame.format.width, frame.format.height
    data = frame.image
    if (w, h, len(data)) != (640, 360, 640 * 360 * 4):
        raise RuntimeError("Unexpected TV display")
    for y in (h // 64, h - 1 - h // 64):
        row = [data[(w * y + (2 * i + 1) * w // 80) * 4 + 1] for i in range(40)]
        marker = read_marker(row)
        if marker is not None:
            return marker, before, after
    return None, before, after


@contextmanager
def process(command, **kwargs):
    with subprocess.Popen(
        command, creationflags=subprocess.CREATE_NO_WINDOW, **kwargs
    ) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()


@contextmanager
def direct(tv, host, folder):
    session = uuid.uuid4().hex
    log = folder / "direct.jsonl"
    command = [
        host,
        "--device",
        "127.0.0.1",
        "--no-audio",
        "--seconds",
        "45",
        "--width",
        "3840",
        "--height",
        "2160",
        "--fps",
        "60",
        "--bitrate",
        "40000",
        "--encoder-profile",
        "baseline",
        "--gop-size",
        "15",
        "--vbv-frames",
        "1",
        "--color-profile",
        "goldfish-compat",
        "--log",
        log,
        "--quiet",
        "--control-stdin",
        "--session-id",
        session,
    ]
    with process(command, stdin=subprocess.PIPE) as child:
        until = time.monotonic() + 9
        while not log.exists() or b'"host_ready"' not in log.read_bytes():
            if child.poll() is not None or time.monotonic() > until:
                raise RuntimeError("Direct failed to capture the desktop")
            time.sleep(0.1)
        tv.shell(
            "am start -W -n dev.livingroom.streamlab/.MainActivity --es host 10.0.2.2 "
            "--es transport tcp --es deviceMode emulator --ez audio false --ez syncVideo false "
            "--ei videoQueueFrames 16 --es decoderMode async --es decoder c2.goldfish.h264.decoder --es videoCodec avc "
            "--ez hideStats true --ei videoWidth 3840 --ei videoHeight 2160 --ei videoFps 60 "
            "--es sessionId " + session
        )
        yield
        child.communicate(b"stop\n", timeout=6)
        if child.returncode:
            raise RuntimeError("Direct exited abnormally")


MOON = "com.limelight"
CACHE = Path(__file__).resolve().parents[1] / "local/sun-ab"


@contextmanager
def sunshine():
    # Only the verified portable release gets a profile. Never point the API at a service.
    with tempfile.TemporaryDirectory(dir=CACHE) as tmp:
        with zipfile.ZipFile(CACHE / "sun.zip") as archive:
            archive.extractall(tmp)
        root = Path(tmp) / "Sunshine"
        config = root / "config"
        config.mkdir(exist_ok=True)
        (config / "sunshine.conf").write_text(CONF)
        apps = {"env": {}, "apps": [{"name": "Desktop", "image-path": "desktop.png"}]}
        (config / "apps.json").write_text(json.dumps(apps))
        key = secrets.token_hex(20)
        exe = root / "sunshine.exe"
        subprocess.run(
            [exe, "--creds", "lab", key],
            cwd=root,
            timeout=18,
            check=True,
            stdout=subprocess.DEVNULL,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        log = root / "startup.log"
        with (
            log.open("wb") as stream,
            process([exe], cwd=root, stdout=stream, stderr=stream) as child,
        ):
            until = time.monotonic() + 45
            while b"Configuration UI available" not in log.read_bytes():
                if child.poll() is not None or time.monotonic() > until:
                    raise RuntimeError("Sunshine failed to start on the test ports")
                time.sleep(0.5)
            check = (
                f"$ports = @(Get-NetTCPConnection -OwningProcess {child.pid} -State Listen); "
                "if (($ports.LocalPort | Sort-Object) -join ',' -ne '48984,48989,48990,49010' "
                "-or ($ports | Where-Object LocalAddress -ne '127.0.0.1')) { exit 1 }"
            )
            subprocess.run(
                ["pwsh", "-NoProfile", "-Command", check], check=True, timeout=15
            )
            yield root, key, log


def button(tv, resource):
    for _ in range(5):
        if resource == "grid_image":
            # Only dismiss the optional TV launcher channel offer on the disposable AVD.
            activity = tv.shell("dumpsys activity activities | grep topResumedActivity")
            if "com.google.android.tvrecommendations/.AddChannelActivity" in activity:
                tv.shell("input keyevent 4")
        for node in tv.ui():
            if node.get("resource-id").endswith("/" + resource):
                return node
        time.sleep(1)
    raise RuntimeError("Expected Moonlight control " + resource)


def configure(tv, root, key):
    subprocess.run(
        [*tv.adb, "install", "-r", CACHE / "moon.apk"], check=True, timeout=45
    )
    tv.shell("pm clear com.limelight")
    tv.shell("am start -W -n com.limelight/.PcView")
    time.sleep(1)
    tv.tap(button(tv, "manuallyAddPc"))
    tv.shell(f"sleep 0.7; input text 10.0.2.2:{PORT}")
    tv.tap(button(tv, "addPcButton"))
    time.sleep(1)
    tv.pair(root, key)
    time.sleep(3)
    button(tv, "grid_image")
    tv.shell("am force-stop com.limelight")
    print("Paired test desktop", flush=True)
    tv.shell("am start -W -n com.limelight/.PcView")
    time.sleep(1)
    tv.tap(button(tv, "settingsButton"))
    time.sleep(0.8)
    # Pinned English TV settings layout. Check each dialog and the resulting bitrate.
    for label, choice in (
        ("Video resolution", "4K"),
        ("Video frame rate", "60 FPS"),
        ("Video bitrate", None),
    ):
        tv.tap(next(n for n in tv.ui() if n.get("text") == label))
        if choice:
            tv.tap(next(n for n in tv.ui() if n.get("text") == choice))
    tv.shell("sleep 0.7; input tap 746 616")
    nodes = tv.ui()
    if not any(n.get("text") == "40.0 Mbps" for n in nodes):
        raise RuntimeError("Moonlight bitrate not confirmed")
    tv.tap(next(n for n in nodes if n.get("resource-id") == "android:id/button1"))
    tv.shell("sleep 0.7; input keyevent 4")
    tv.shell("am force-stop com.limelight")


def desktop(tv):
    tv.shell("am start -W -n com.limelight/.PcView")
    time.sleep(2)
    tv.tap(next(n for n in tv.ui() if n.get("text") == NAME))
    time.sleep(1)
    return button(tv, "grid_image")


def percentile(values, percent):
    return round(sorted(values)[math.ceil(len(values) * percent / 100) - 1], 2)


def summarize(source, presentations, samples, duration):
    header, *rows = source.splitlines()
    _, w, h, hz = header.split()
    ticks = dict(tuple(map(int, line.split())) for line in rows)
    ranges = []
    for marker, before, after in samples:
        if marker in ticks:
            bounds = sample_bounds(
                *(v * 1_000_000_000 // int(hz) for v in (ticks[marker], before, after))
            )
            if bounds:
                ranges.append(bounds)
    if len(ranges) < len(samples) * 0.9:
        raise RuntimeError(f"Only {len(ranges)} verified source markers")
    times = sorted(set(presentations))
    gaps = frame_gaps(times)
    if not gaps:
        raise RuntimeError("No SurfaceFlinger intervals")
    return {
        "desktop": f"{w}x{h}",
        "source_fps": round(
            (len(ticks) - 1) * int(hz) / (max(ticks.values()) - min(ticks.values())), 2
        ),
        "present_count": len(times),
        "seconds": round(duration, 3),
        "fps": round(len(times) / duration, 2),
        "gap_p95_ms": percentile(gaps, 95),
        "max_gap_ms": round(max(gaps), 2),
        "over_25_ms": sum(x > 25 for x in gaps),
        "samples": len(ranges),
        "age_p50_ms": [percentile(col, 50) for col in zip(*ranges)],
        "age_p95_ms": [percentile(col, 95) for col in zip(*ranges)],
        "probe_p95_ms": percentile([b - a for a, b in ranges], 95),
    }


def record(tv, snap, folder, package):
    until = time.monotonic() + 20
    while sample(snap)[0] is None:
        if time.monotonic() > until:
            raise RuntimeError(f"No desktop marker from {package}")
        time.sleep(0.3)
    time.sleep(3)
    trace = SurfaceTrace(tv.shell, package)
    trace.poll()
    start = time.monotonic()
    previous = {t[1] for t in trace.fences}
    while time.monotonic() - start < 10:
        time.sleep(0.65)
        trace.poll()
    duration = time.monotonic() - start
    trace.save(folder)
    presentations = sorted({t[1] for t in trace.fences} - previous)
    samples = []
    for i in range(40):
        time.sleep(0.097 + (i % 5) * 0.009)
        samples.append(sample(snap))
    data = {"presentations": presentations, "samples": samples, "duration": duration}
    (folder / "measurements.json").write_text(json.dumps(data))
    return data


def trial(args, tv, snap, server, package, index):
    root, key, log = server
    moon = package == MOON
    name = "sunshine" if moon else "direct"
    folder = args.output / f"{name}-{index}"
    folder.mkdir()
    print(f"Starting {folder.name}", flush=True)
    tile = desktop(tv) if moon else None
    offset = log.stat().st_size
    tv.shell("logcat -c")
    src = folder / "source.txt"
    try:
        with (
            src.open("w") as frames,
            process(
                [args.host.with_name("sofalink-scene-window.exe")], stdout=frames
            ) as scene,
        ):
            time.sleep(0.8)
            if scene.poll() is not None:
                raise RuntimeError("D3D scene failed")
            if moon:
                tv.tap(tile)
            with nullcontext() if moon else direct(tv, args.host, folder):
                data = record(tv, snap, folder, package)
                if scene.poll() is not None:
                    raise RuntimeError("Scene ended before sampling completed")
                codecs = tv.shell(
                    "logcat -d -s CCodecConfig:D CCodec:D com.limelight.LimeLog:I"
                )
                if not all(
                    s in codecs
                    for s in (
                        "c2.goldfish.h264.decoder",
                        "raw.crop.height = 2160",
                        "raw.crop.width = 3840",
                    )
                ):
                    raise RuntimeError("Expected 4K AVC Goldfish decode")
                if moon:
                    section = log.read_bytes()[offset:]
                    if b"60 fps" not in section or b"H.264" not in section:
                        raise RuntimeError("Expected 60 fps H.264 NVENC")
    finally:
        tv.shell("am force-stop", package)
        if moon:
            time.sleep(1)
            api(root, key, "apps/close", {})
    result = summarize(src.read_text(), **data)
    (folder / "result.json").write_text(json.dumps(result, indent=2))
    print(name, result, flush=True)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--first", choices=["direct", "sunshine"], default="direct")
    parser.add_argument("--host", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--pid", type=int, required=True)
    parser.add_argument("--rounds", type=int, required=True)
    parser.add_argument("--adb", required=True)
    parser.add_argument("--serial", choices=["emulator-5580"], required=True)
    args = parser.parse_args()
    sys.path.append(str(CACHE))
    tv = TV(args.adb, args.serial)
    snap = connect(args.pid)
    snap()
    with sunshine() as server:
        print("Configuring Moonlight", flush=True)
        configure(tv, *server[:2])
        order = (PACKAGE, MOON) if args.first == "direct" else (MOON, PACKAGE)
        results = {}
        for index in range(1, args.rounds + 1):
            for package in order if index % 2 else reversed(order):
                name = "sunshine" if package == MOON else "direct"
                results[f"{name}-{index}"] = trial(
                    args, tv, snap, server, package, index
                )
        (args.output / "summary.json").write_text(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()

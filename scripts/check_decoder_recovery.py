"""Drop one HEVC RTP packet on a private loopback stream to the disposable TV."""
import argparse
import json
from pathlib import Path
import socket
import subprocess
import time
import uuid

from run_latency import PACKAGE


def relay(source, tv):
    frames = 0
    dropped = None
    while True:
        header = source.read(2)
        if not header:
            return dropped
        size = int.from_bytes(header, "big")
        packet = source.read(size)
        if len(header) != 2 or size < 15 or len(packet) != size:
            raise ValueError("Truncated HEVC RTP")
        kind = (packet[12] >> 1) & 63
        if kind == 49:
            kind = packet[14] & 63
        if frames >= 90 and dropped is None and kind < 16:
            dropped = int.from_bytes(packet[4:8], "big")
        else:
            tv.sendall(header + packet)
        if packet[1] & 128:
            frames += 1


def verify_restart(events, dropped):
    # Bounded 10 s stream, RTP starts at zero without wrap.
    headers = {e["rtp"] for e in events if e["type"] == "hevc_idr" and e["vps"]}
    first = min((row for e in events if e["type"] == "client_frames"
                 for row in e["trace"]["outputs"] if row[0] > dropped),
                key=lambda row: row[0], default=None)
    if first is None or len(first) < 15 or first[0] not in headers or first[14] != 0:
        raise RuntimeError("Expected full HEVC parameters on first decoded IDR after loss")


def verify(log, dropped, mode="deadline"):
    events = [json.loads(line) for line in log.read_text(encoding="utf8").splitlines()]
    samples = [e["metrics"] for e in events if e["type"] == "client"]
    if dropped is None or not samples or any(m.get("decoderMode") != mode for m in samples):
        raise RuntimeError(f"Missing loss injection or {mode} decoder telemetry")
    before = [m for m in samples if m["lostPackets"] == 0 and m["codecRendered"] >= 30]
    after = [m for m in samples if m["lostPackets"] == 1 and m["decoderResets"] == 1]
    if (not before or len(after) < 2 or samples[-1]["decoderResets"] != 1
            or after[-1]["keyframeRequests"] <= before[-1]["keyframeRequests"]
            or after[-1]["codecRendered"] - after[0]["codecRendered"] < 60):
        raise RuntimeError(f"Expected one reset and sustained rendering after RTP {dropped}. See {log}")
    verify_restart(events, dropped)
    print(f"HEVC {mode} recovery OK. Dropped RTP {dropped}, one reset, "
          f"{after[-1]['codecRendered'] - after[0]['codecRendered']} subsequent render callbacks")


def run(args, mode):
    def adb(*command):
        return subprocess.check_output([args.adb, "-s", args.serial, "shell", *command],
                                       timeout=12, encoding="utf8", errors="replace")

    session = uuid.uuid4().hex
    log = args.output / f"decoder-recovery-{session}.jsonl"
    command = [args.host, "--device", "127.0.0.1", "--test-pattern", "--benchmark-black",
               "--benchmark-hevc", "--hevc-refresh-headers", "--no-audio", "--diagnostics",
               "--seconds", "10", "--gop-size", "30", "--fps", "30", "--width", "1280",
               "--height", "720", "--session-id", session, "--log", log, "--quiet", "--control-stdin"]
    with socket.create_server(("127.0.0.1", 0)) as proxy, subprocess.Popen(command, stdin=subprocess.PIPE) as host:
        try:
            proxy.settimeout(6)
            deadline = time.monotonic() + 8
            while not log.exists() or b'"host_ready"' not in log.read_bytes():
                if host.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("HEVC host failed to start")
                time.sleep(.05)
            adb("am", "start", "-W", "-n", PACKAGE + "/.MainActivity",
                "--es", "host", "10.0.2.2", "--ei", "port", str(proxy.getsockname()[1]),
                "--es", "deviceMode", "emulator", "--es", "transport", "tcp",
                "--es", "decoderMode", mode, "--es", "videoCodec", "hevc",
                "--es", "decoder", "c2.goldfish.hevc.decoder", "--ez", "audio", "false",
                "--ez", "diagnostics", "true", "--ei", "videoWidth", "1280",
                "--ei", "videoHeight", "720", "--ei", "videoFps", "30", "--es", "sessionId", session)
            tv, _ = proxy.accept()
            with tv, socket.create_connection(("127.0.0.1", 5004), 4) as conn, conn.makefile("rb") as source:
                tv.settimeout(4)
                tv.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                dropped = relay(source, tv)
            if host.wait(timeout=6):
                raise RuntimeError("HEVC host failed")
            verify(log, dropped, mode)
        finally:
            if host.poll() is None:
                try:
                    host.communicate(b"stop\n", timeout=6)
                except subprocess.TimeoutExpired:
                    host.kill()
            adb("am", "force-stop", PACKAGE)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--adb", required=True)
    parser.add_argument("--serial", required=True)
    parser.add_argument("--host", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    for mode in ("deadline", "adaptive"):
        run(args, mode)

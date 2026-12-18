"""Exercise the Rust media executable with synthetic sources, no desktop, TV or Python media libraries."""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time
import unittest
import uuid


class Loopback(unittest.TestCase):
    def test_capability_probe_checks_real_encoder_without_capturing_desktop(self):
        mode = dict(width=1280, height=720, fps=30)
        # Unsupported mono request deliberately skips probing the live WASAPI endpoint.
        request = dict(version=1, video=mode, codec="avc", color="sdr709", bitrate_kbit=8000,
                       audio=dict(sample_rate=48000, channels=1, sample_format="pcm_s16_le"),
                       require_low_latency_audio=False)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "request.json"
            path.write_text(json.dumps(request), encoding="utf-8")
            out = subprocess.check_output([os.environ["SOFALINK_RUST_HOST"], "--probe-request", path],
                                          timeout=15)
        reply = json.loads(out)
        self.assertEqual(reply["version"], 1)
        self.assertEqual(reply["audio"], [])
        self.assertEqual(reply["video"][0]["mode"], mode)
        self.assertTrue(reply["video"][0]["baseline"])
        self.assertTrue(reply["video"][0]["hardware"])

    def test_direct_slow_diagnostic_reader(self):
        exe = os.environ["SOFALINK_RUST_HOST"]
        if Path(exe).stem != "sofalink-direct":
            self.skipTest("Direct diagnostic pipeline")
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "events.jsonl"
            args = [exe, "--device", "127.0.0.1", "--test-pattern", "--benchmark-black",
                    "--no-audio", "--diagnostics", "--width", "1280", "--height", "720",
                    "--fps", "60", "--seconds", "2", "--log", log]
            with subprocess.Popen(args, stdout=subprocess.PIPE) as host:
                try:
                    # Pause a real pipe reader while Direct continues to draw.
                    deadline = time.monotonic() + 8
                    while not log.exists() or b'"host_ready"' not in log.read_bytes():
                        if time.monotonic() > deadline or host.poll() is not None:
                            self.fail("Direct did not start")
                        time.sleep(.005)
                    time.sleep(.6)
                    output, _ = host.communicate(timeout=6)
                finally:
                    if host.poll() is None:
                        host.kill()
            self.assertEqual(host.returncode, 0)
            lines = log.read_bytes().splitlines()
            self.assertEqual(lines, output.splitlines())
            events = [json.loads(line) for line in lines]
            self.assertEqual(events[-1]["type"], "host_stopped")
            frames = [e["rows"][0][1] for e in events if e["type"] == "host_frames"]
            self.assertGreater(len(frames), 20)
            gap_ms = max(b - a for a, b in zip(frames, frames[1:])) / 1e6
            self.assertLess(gap_ms, 250, f"reader blocked drawing for {gap_ms:.1f} ms")
            self.assertEqual(events[0]["log_mode"], "background")
            stats = events[-1]["log_stats"]
            self.assertEqual(stats["written_before_stop"], len(events) - 1)
            self.assertGreater(stats["max_output_ns"], 250_000_000)
            self.assertGreater(stats["max_serialize_ns"], 0)
            self.assertGreater(events[-1]["max_scan_ns"], 0)
            print(f"max draw gap {gap_ms:.2f} ms, stalled output {stats['max_output_ns']/1e6:.2f} ms")

    def test_direct_subscription_repair_and_per_connection_audio(self):
        exe = os.environ["SOFALINK_RUST_HOST"]
        if Path(exe).stem != "sofalink-direct":
            self.skipTest("Direct delivery protocol")
        session = uuid.uuid4().hex
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "events.jsonl"
            args = [exe, "--device", "127.0.0.1", "--test-pattern", "--test-tone",
                    "--transport", "udp", "--network-test", "loss", "--audio-codec", "opus5",
                    "--seconds", "15", "--control-stdin", "--session-id", session, "--log", log,
                    "--width", "1280", "--height", "720", "--fps", "30", "--bitrate", "8000", "--quiet"]
            with subprocess.Popen(args, stdin=subprocess.PIPE) as host:
                try:
                    deadline = time.monotonic() + 12
                    while not log.exists() or b'"host_ready"' not in log.read_bytes():
                        if host.poll() is not None or time.monotonic() > deadline:
                            self.fail("Direct did not start")
                        time.sleep(0.05)
                    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as video:
                        video.connect(("127.0.0.1", 5004))
                        video.settimeout(0.15)
                        video.send(b"SLH1wrong")
                        with self.assertRaises(TimeoutError):
                            video.recv(1500)
                        video.send(b"SLH1" + session.encode("ascii"))
                        video.settimeout(2)
                        shards = {}
                        # Frame 2 has its first shard removed before transmission.
                        while 0x8000 not in shards:
                            packet = video.recv(1500)
                            magic, frame, size, tag, group, reserved = struct.unpack("!4sIIHBB", packet[:16])
                            self.assertEqual((magic, group, reserved), (b"SLF1", 8, 0))
                            self.assertLessEqual(len(packet), 1200)
                            self.assertLessEqual(frame, 2)
                            if frame == 2:
                                shards[tag] = packet[16:]
                        self.assertNotIn(0, shards)
                        restored = bytearray(shards[0x8000])
                        for index in range(1, min(8, (size + 1183) // 1184)):
                            for j, byte in enumerate(shards[index]):
                                restored[j] ^= byte
                        length, header, payload = struct.unpack("!HBB", restored[:4])
                        self.assertTrue(12 <= length <= 1200)
                        self.assertEqual((header >> 6, payload & 127), (2, 96))
                    for negotiated in (True, False, True):
                        with socket.create_connection(("127.0.0.1", 5006), 4) as audio, audio.makefile("rb") as stream:
                            if negotiated:
                                audio.sendall(b"SLO1")
                            magic, size, _, _ = struct.unpack(">4sIQq", stream.read(24))
                            self.assertEqual((magic, size), (b"LHO5", 60) if negotiated else (b"LHPA", 1920))
                            self.assertEqual(len(stream.read(size)), size)
                    host.communicate(b"stop\n", timeout=6)
                    self.assertEqual(host.returncode, 0)
                finally:
                    if host.poll() is None:
                        host.kill()

    def test_media_wire_and_graceful_exit(self):
        session = uuid.uuid4().hex
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "events.jsonl"
            args = [os.environ["SOFALINK_RUST_HOST"], "--device", "127.0.0.1", "--test-pattern",
                    "--test-tone", "--control-stdin", "--session-id", session, "--log", log,
                    "--diagnostics", "--width", "1280", "--height", "720", "--fps", "30",
                    "--bitrate", "8000", "--gop-size", "15", "--encoder-profile", "baseline",
                    "--color-profile", "goldfish-compat", "--quiet"]

            direct = Path(args[0]).stem == "sofalink-direct"
            asynchronous = os.environ.get("SOFALINK_NVENC_ASYNC", "").lower() in {"1", "true", "yes", "on"}

            def events():
                if not log.exists():
                    return []
                lines = log.read_bytes().split(b"\n")
                return [json.loads(row) for row in lines[:-1] if row]

            with subprocess.Popen(args, stdin=subprocess.PIPE) as host:
                try:
                    deadline = time.monotonic() + 20
                    while not any(e["type"] == "host_ready" for e in events()):
                        if host.poll() is not None or time.monotonic() >= deadline:
                            self.fail(f"Media startup failed: {events()[-1:]}")
                        time.sleep(.05)
                    with socket.create_connection(("127.0.0.1", 5004), 4) as video, \
                         video.makefile("rb") as stream:
                        size = int.from_bytes(stream.read(2), "big")
                        packet = stream.read(size)
                        self.assertTrue(12 <= size <= 1200)
                        self.assertEqual(len(packet), size)
                        self.assertEqual((packet[0] >> 6, packet[1] & 127), (2, 96))
                    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as feedback:
                        feedback.settimeout(3)
                        feedback.connect(("127.0.0.1", 5005))
                        feedback.send(json.dumps(dict(sessionId=session, type="clock_ping",
                                                      sequence=5, clientNs=1234)).encode())
                        pong = json.loads(feedback.recv(1024))
                        self.assertEqual((pong["type"], pong["sequence"], pong["clientNs"]),
                                         ("clock_pong", 5, 1234))
                        self.assertGreaterEqual(pong["hostSendNs"], pong["hostReceiveNs"])
                        feedback.send(json.dumps(dict(sessionId="old", sequence=7)).encode())
                        raw = json.dumps(dict(sessionId=session, sequence=8, padding="x"*2000)).encode()
                        for i in (1, 1, 0):
                            feedback.send(struct.pack("!4sQHHI", b"SLT1", 2, i, 2, len(raw))
                                          + raw[i*1180:(i+1)*1180])
                        for _ in range(2):
                            feedback.send(json.dumps(dict(sessionId=session, type="keyframe_request",
                                                          sequence=9)).encode())
                    frames = []
                    for _ in range(2):
                        with socket.create_connection(("127.0.0.1", 5006), 4) as audio, \
                             audio.makefile("rb") as stream:
                            for _ in range(4):
                                magic, size, pts, offset = struct.unpack(">4sIQq", stream.read(24))
                                self.assertEqual((magic, size), (b"LHPA", 1920))
                                self.assertTrue(any(stream.read(size)))
                                frames.append((pts, offset))
                        time.sleep(.1)
                    self.assertTrue(all(a[0] < b[0] for a,b in zip(frames, frames[1:])))
                    host.communicate(b"stop\n", timeout=6)
                    self.assertEqual(host.returncode, 0)
                finally:
                    if host.poll() is None:
                        host.kill()
            data = events()
            self.assertTrue(all(e["session_id"] == session for e in data))
            self.assertEqual(data[-1]["type"], "host_stopped")
            self.assertEqual([e["metrics"]["sequence"] for e in data if e["type"] == "client"], [8])
            self.assertEqual([e["accepted"] for e in data if e["type"] == "keyframe_requested"], [True])
            self.assertEqual([e["video_rtp_offset_ns"] for e in data if e["type"] == "media_clock"],
                             [frames[0][1]])
            self.assertTrue(all(offset == frames[0][1] for _,offset in frames))
            self.assertTrue(any(e["type"] == "host_frames" for e in data))
            self.assertTrue(any(e["type"] == "encoder_frames" for e in data))
            if direct:
                self.assertEqual(data[0]["nvenc_async"], asynchronous)
                self.assertEqual(data[0]["send_window"], 2)
                if not os.environ.get("SOFALINK_NVENC_PRESET_PASSES"):
                    self.assertEqual(data[0]["nvenc_multipass"], 0)
                timings = [e for e in data if e["type"] == "nvenc_timing"]
                self.assertGreater(len(timings), 2)
                self.assertEqual(len(timings), sum(len(e["rows"]) for e in data if e["type"] == "host_frames"))
                stamps = [e["pts_ns"] for e in timings]
                self.assertEqual(sorted(set(stamps)), stamps)
                for e in timings:
                    stages = ("map", "submit", "wait", "dispatch", "lock", "copy", "unlock", "unmap")
                    self.assertEqual(sum(e[key + "_ns"] for key in stages), e["total_ns"])
                    self.assertIn(e["in_flight"], (1, 2) if asynchronous else (1,))
                    if not asynchronous:
                        self.assertEqual(e["wait_ns"], 0)


if __name__ == "__main__":
    unittest.main(verbosity=2)

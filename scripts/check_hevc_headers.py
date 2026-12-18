"""Verify HEVC recovery using real Direct RTP on a locked synthetic loopback session."""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import unittest
import uuid


def read_unit(stream, max_packet):
    types = set()
    while True:
        size = int.from_bytes(stream.read(2), "big")
        packet = stream.read(size)
        if not 15 <= size <= max_packet or len(packet) != size:
            raise ValueError("Truncated HEVC RTP")
        kind = (packet[12] >> 1) & 63
        types.add(packet[14] & 63 if kind == 49 else kind)
        if packet[1] & 128:
            return types


class HeaderRecovery(unittest.TestCase):
    def test_initial_idr_periodic_idr_requested_idr_and_reconnect(self):
        self.check_stream(False)

    def test_large_tcp_records_preserve_recovery(self):
        self.check_stream(True)

    def test_threaded_sender_starts_replacement_peer_on_fresh_headers(self):
        self.check_stream(True, 2)

    def test_timed_out_peer_with_queued_frames_cannot_feed_replacement(self):
        from check_sender import read_frame
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "timeout.jsonl"
            command = [os.environ["SOFALINK_RUST_HOST"], "--device", "127.0.0.1",
                       "--test-pattern", "--benchmark-scene", "--benchmark-hevc", "--no-audio",
                       "--hevc-refresh-headers", "--hevc-wide-rtp", "--send-window", "3",
                       "--fps", "60", "--width", "3840", "--height", "2160", "--bitrate", "40000",
                       "--seconds", "10", "--log", log, "--quiet", "--diagnostics", "--control-stdin"]
            with subprocess.Popen(command, stdin=subprocess.PIPE) as host:
                try:
                    deadline = time.monotonic() + 6
                    while not log.exists() or b'"host_ready"' not in log.read_bytes():
                        if host.poll() is not None or time.monotonic() > deadline:
                            self.fail("Direct did not start")
                        time.sleep(.02)
                    with socket.socket() as slow:
                        slow.settimeout(3)
                        slow.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 32768)
                        slow.connect(("127.0.0.1", 5004))
                        with slow.makefile("rb") as source:
                            first, _, _ = read_frame(source, None)
                            # Leave the old peer open and unread beyond the 200 ms write timeout.
                            time.sleep(.55)
                            with socket.create_connection(("127.0.0.1", 5004), 3) as fresh, fresh.makefile("rb") as stream:
                                stamp, seq, kinds = read_frame(stream, None)
                                self.assertGreater(stamp - first, 27_000)
                                self.assertTrue({32, 33, 34} <= kinds and kinds & {19, 20})
                                for _ in range(12):
                                    later, seq, _ = read_frame(stream, seq)
                                    self.assertGreater(later, stamp)
                                    stamp = later
                                host.communicate(b"stop\n", timeout=5)
                finally:
                    if host.poll() is None:
                        host.kill()
            self.assertEqual(host.returncode, 0)
            stats = json.loads(log.read_bytes().splitlines()[-1])["sender"]
            self.assertEqual(stats["peak"], 3)
            self.assertEqual(stats["errors"], 1)
            self.assertGreater(stats["skipped"], 0)

    def check_stream(self, wide, window=0):
        max_packet = 16384 if wide else 1200
        session = uuid.uuid4().hex
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "events.jsonl"
            command = [os.environ["SOFALINK_RUST_HOST"], "--device", "127.0.0.1",
                       "--test-pattern", "--benchmark-black", "--benchmark-hevc", "--no-audio",
                       "--seconds", "12", "--gop-size", "30", "--fps", "30", "--width", "1280",
                       "--height", "720", "--session-id", session, "--log", log, "--quiet",
                       "--control-stdin", "--hevc-refresh-headers"]
            command.extend(["--send-window", str(window)])
            if wide:
                command.append("--hevc-wide-rtp")
            with subprocess.Popen(command, stdin=subprocess.PIPE) as host:
                try:
                    deadline = time.monotonic() + 6
                    while not log.exists() or b'"host_ready"' not in log.read_bytes():
                        if host.poll() is not None or time.monotonic() >= deadline:
                            self.fail("No synthetic HEVC stream")
                        time.sleep(.05)
                    headers = {32, 33, 34}
                    for attempt in range(2):
                        with socket.create_connection(("127.0.0.1", 5004), 3) as conn, conn.makefile("rb") as stream:
                            first = read_unit(stream, max_packet)
                            self.assertTrue(headers <= first and first & {19, 20}, first)
                            if attempt:
                                break
                            for _ in range(32):
                                unit = read_unit(stream, max_packet)
                                if unit & {19, 20}:
                                    self.assertFalse(unit & headers)
                                    break
                            else:
                                self.fail("No periodic IDR")
                            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as feedback:
                                request = dict(type="keyframe_request", sessionId=session, sequence=1)
                                feedback.sendto(json.dumps(request).encode(), ("127.0.0.1", 5005))
                            for _ in range(15):
                                unit = read_unit(stream, max_packet)
                                if unit & {19, 20}:
                                    self.assertTrue(headers <= unit, unit)
                                    break
                            else:
                                self.fail("Refresh did not produce an immediate IDR")
                finally:
                    if host.poll() is None:
                        host.communicate(b"stop\n", timeout=5)
                self.assertEqual(host.returncode, 0)


if __name__ == "__main__":
    unittest.main(verbosity=2)

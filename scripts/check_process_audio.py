"""Opt-in Windows check. Only the test process's quiet generated tone is captured."""
import json
import math
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time
import wave
import winsound


def main():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "tone.wav"
        log = Path(tmp) / "audio.jsonl"
        with wave.open(str(path), "wb") as output:
            output.setparams((2, 2, 48000, 0, "NONE", ""))
            output.writeframes(b"".join(struct.pack("<hh", *([round(48 * math.sin(i * math.tau / 100))] * 2))
                                        for i in range(48000)))
        args = [os.environ["SOFALINK_RUST_HOST"], "--device", "127.0.0.1",
                "--test-pattern", "--audio-include-pid", str(os.getpid()),
                "--control-stdin", "--quiet", "--log", str(log)]
        with subprocess.Popen(args, stdin=subprocess.PIPE) as child:
            try:
                deadline = time.monotonic() + 12
                while not log.exists() or b'"host_ready"' not in log.read_bytes():
                    if child.poll() is not None or time.monotonic() > deadline:
                        last = log.read_text(encoding="utf-8").splitlines()[-1:] if log.exists() else []
                        raise RuntimeError(f"WASAPI process loopback failed to start (exit {child.poll()}, {last})")
                    time.sleep(.02)
                samples = []
                with socket.create_connection(("127.0.0.1", 5006), 3) as client, client.makefile("rb") as stream:
                    winsound.PlaySound(str(path), winsound.SND_FILENAME | winsound.SND_ASYNC |
                                       winsound.SND_LOOP | winsound.SND_NODEFAULT)
                    last = -1
                    while len(samples) < 48000 and time.monotonic() < deadline:
                        magic, size, pts, offset = struct.unpack(">4sIQq", stream.read(24))
                        if magic != b"LHPA" or not 4 <= size <= 65536 or pts <= last or offset != 0:
                            raise RuntimeError("Invalid PCM timing or framing")
                        last = pts
                        samples.extend(x for x, _ in struct.iter_unpack("<hh", stream.read(size)))
                child.communicate(b"stop\n", timeout=6)
            finally:
                winsound.PlaySound(None, 0)
                if child.poll() is None:
                    child.kill()
        # Score short blocks so device clock drift does not cancel the signal.
        powers = []
        for i in range(0, len(samples) - 999, 1000):
            block = samples[i:i+1000]
            def power(frequency):
                return abs(sum(x * complex(math.cos(t*frequency), math.sin(t*frequency))
                               for t, x in enumerate(block)))
            powers.append(power(math.tau / 100) > max(100, power(math.tau / 80) * 5))
        if child.returncode or sum(powers) < 10 or json.loads(log.read_bytes().splitlines()[-1])["type"] != "host_stopped":
            raise RuntimeError(f"Process audio validation failed ({sum(powers)} matching tone blocks)")
        print(f"PASS WASAPI included this process's 480 Hz tone in {sum(powers)} blocks")


if __name__ == "__main__":
    main()

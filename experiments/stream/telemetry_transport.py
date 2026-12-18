"""Bounded reassembly for SLT1 telemetry; small legacy JSON packets remain valid."""
from collections import OrderedDict
import struct
import time

HEADER = struct.Struct('!4sQHHI')
DATAGRAM = 1200
CHUNK = DATAGRAM - HEADER.size
MAX_MESSAGE = 16384


class TelemetryAssembler:
    def __init__(self):
        self.pending = OrderedDict()

    def accept(self, data, peer, now=None):
        now = time.monotonic() if now is None else now
        for key in list(self.pending):
            if now - self.pending[key][0] > 2:
                del self.pending[key]
        if not data.startswith(b'SLT1'):
            return data if len(data) <= MAX_MESSAGE else None
        if not HEADER.size < len(data) <= DATAGRAM:
            return None
        _, message, index, count, total = HEADER.unpack_from(data)
        if not 0 < total <= MAX_MESSAGE or count != (total + CHUNK - 1) // CHUNK or index >= count:
            return None
        payload = data[HEADER.size:]
        expected = min(CHUNK, total - index * CHUNK)
        if len(payload) != expected:
            return None
        key = (peer, message)
        if key not in self.pending:
            if len(self.pending) >= 64:
                self.pending.popitem(last=False)
            self.pending[key] = (now, count, total, {})
        _, old_count, old_total, parts = self.pending[key]
        if (count, total) != (old_count, old_total):
            del self.pending[key]
            return None
        if index in parts and parts[index] != payload:
            del self.pending[key]
            return None
        parts[index] = payload
        if len(parts) != count:
            return None
        del self.pending[key]
        return b''.join(parts[i] for i in range(count))

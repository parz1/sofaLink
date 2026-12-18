import unittest
import os
from pathlib import Path
from telemetry_transport import TelemetryAssembler, HEADER, CHUNK


def fragments(data, identity=1):
    count = (len(data) + CHUNK - 1) // CHUNK
    return [HEADER.pack(b'SLT1', identity, i, count, len(data)) + data[i*CHUNK:(i+1)*CHUNK]
            for i in range(count)]


class TransportTest(unittest.TestCase):
    @unittest.skipUnless(os.environ.get('SOFALINK_TELEMETRY_FIXTURES'), 'Java fixtures not requested')
    def test_java_wire_packets(self):
        receiver = TelemetryAssembler()
        result = None
        for path in sorted(Path(os.environ['SOFALINK_TELEMETRY_FIXTURES']).glob('telemetry-*.bin'), reverse=True):
            result = receiver.accept(path.read_bytes(), 'tv', 0)
        self.assertEqual(result, b'{' * 4097)

    def test_reorder_duplicate_and_unicode(self):
        data = ('{"status":"正在播放","padding":"' + 'x'*3000 + '"}').encode()
        parts = fragments(data)
        receiver = TelemetryAssembler()
        self.assertIsNone(receiver.accept(parts[-1], 'tv', 0))
        self.assertIsNone(receiver.accept(parts[-1], 'tv', 0))
        result = None
        for packet in parts[:-1]:
            result = receiver.accept(packet, 'tv', 0)
        self.assertEqual(result, data)
        self.assertFalse(receiver.pending)

    def test_loss_expiry_and_peer_isolation(self):
        parts = fragments(b'x'*2400)
        receiver = TelemetryAssembler()
        receiver.accept(parts[0], 'tv', 0)
        receiver.accept(parts[1], 'other', 0)
        self.assertIsNone(receiver.accept(parts[2], 'tv', 3))
        self.assertEqual(len(receiver.pending), 1)

    def test_bounds_and_legacy(self):
        receiver = TelemetryAssembler()
        self.assertEqual(receiver.accept(b'{"sequence":1}', 'tv', 0), b'{"sequence":1}')
        self.assertIsNone(receiver.accept(HEADER.pack(b'SLT1', 1, 0, 1, 999999) + b'x', 'tv', 0))
        self.assertIsNone(receiver.accept(b'SLT1', 'tv', 0))
        for identity in range(100):
            receiver.accept(fragments(b'x'*2400, identity)[0], 'tv', 0)
        self.assertEqual(len(receiver.pending), 64)


if __name__ == '__main__':
    unittest.main()

package dev.livingroom.streamlab;

import java.nio.ByteBuffer;
import java.util.Arrays;

/** One video receive thread. A frame is delivered atomically or declared lost. */
final class FecReceiver {
    interface Sink { void frame(byte[] bytes, int size, long firstNs); }
    private static final int SHARD = 1184, MAX = 3 * 1024 * 1024;
    private static final long WAIT_NS = 12_000_000L;

    private static final class Frame {
        byte[] data = new byte[0];
        boolean[] received = new boolean[0];
        byte[][] parity = new byte[0][];
        int size, group, count, missing;
        long first;
        boolean active;

        void begin(int size, int group, long now) {
            this.size = size;
            this.group = group;
            first = now;
            active = true;
            count = missing = (size + SHARD - 1) / SHARD;
            if (data.length < size) {
                data = new byte[count * SHARD];
                received = new boolean[count];
            }
            Arrays.fill(received, false);
            int groups = group == 0 ? 0 : (count + group - 1) / group;
            if (parity.length < groups) parity = new byte[groups][];
            else Arrays.fill(parity, null);
        }

        boolean add(byte[] packet, int length, int index, boolean check) {
            if (!check) {
                if (received[index]) return false;
                System.arraycopy(packet, 16, data, index * SHARD, length - 16);
                received[index] = true;
                missing--;
                if (group == 0) return false;
            }
            int slot = index / group;
            if (check) parity[slot] = Arrays.copyOfRange(packet, 16, length);
            byte[] xor = parity[slot];
            if (xor == null) return false;
            int start = slot * group, end = Math.min(count, start + group);
            int absent = -1;
            for (int i=start; i<end; i++) if (!received[i]) {
                if (absent >= 0) return false;
                absent = i;
            }
            if (absent < 0) return false;
            for (int i=start; i<end; i++) if (i != absent) {
                int offset = i * SHARD, n = Math.min(SHARD, size - offset);
                for (int j=0; j<n; j++) xor[j] ^= data[offset+j];
            }
            System.arraycopy(xor, 0, data, absent * SHARD, SHARD);
            received[absent] = true;
            missing--;
            parity[slot] = null;
            return true;
        }
    }

    private final Frame[] frames = {new Frame(),new Frame(),new Frame(),new Frame()};
    private final Sink sink;
    private final Runnable loss;
    private boolean started;
    private int next;
    volatile long repaired, lost, malformed, packets;

    FecReceiver(Sink sink, Runnable loss) {
        this.sink = sink;
        this.loss = loss;
    }

    void accept(byte[] packet, int length, long now) {
        if (length < 17 || length > 1200 || length > packet.length) { malformed++; return; }
        ByteBuffer header = ByteBuffer.wrap(packet);
        int magic = header.getInt(), id = header.getInt(), size = header.getInt();
        int tag = header.getShort() & 65535, index = tag & 32767;
        int group = header.get() & 255;
        boolean check = tag >= 32768;
        if (magic != 0x534c4631 || header.get() != 0 || size <= 0 || size > MAX ||
                (group != 0 && group != 4 && group != 8 && group != 16) ||
                index * SHARD >= size || (check && (group == 0 || index % group != 0)) ||
                length != 16 + (check ? SHARD : Math.min(SHARD, size-index*SHARD))) {
            malformed++;
            return;
        }
        packets++;
        if (!started) { started = true; next = id; }
        int distance = id - next; // modular sequence, at most four live slots
        if (distance < 0) return;
        if (distance >= frames.length) {
            // Evict only the slots we need. Complete successors can include
            // the recovery IDR. Bound work even on a large sequence jump.
            for (int i = 0; i < frames.length && id - next >= frames.length; i++) {
                advance();
            }
            if (id - next >= frames.length) {
                lost += id - next;
                next = id;
                loss.run();
            }
        }
        Frame f = frames[id & 3];
        if (!f.active) f.begin(size, group, now);
        if (f.size != size || f.group != group) { malformed++; return; }
        if (f.add(packet, length, index, check)) repaired++;
        expire(now);
    }

    void expire(long now) {
        for (int i=0; i<frames.length; i++) {
            Frame f = frames[next & 3];
            if (!f.active || f.missing != 0) {
                long since = Long.MAX_VALUE;
                for (Frame later : frames) if (later != f && later.active) since = Math.min(since, later.first);
                boolean expired = f.active && now - f.first >= 60_000_000L;
                if (!expired && (since == Long.MAX_VALUE || now - since < WAIT_NS)) break;
            }
            advance();
        }
    }

    private void advance() {
        Frame f = frames[next & 3];
        if (f.active && f.missing == 0) {
            sink.frame(f.data, f.size, f.first);
        } else {
            lost++;
            loss.run();
        }
        f.active = false;
        next++;
    }
}

package dev.livingroom.streamlab;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;
import static org.junit.Assert.*;
import org.junit.Test;

public class FecReceiverTest {
    final List<Integer> delivered = new ArrayList<>();
    int losses;
    final FecReceiver receiver = new FecReceiver((bytes, size, ns) -> {
        assertEquals(1186, size);
        assertEquals(12, bytes[1184]);
        assertEquals(3, bytes[1185]);
        delivered.add((int)ns);
    }, () -> losses++);

    void send(int id, int index, long ns) {
        byte[] buf = ByteBuffer.allocate(index == 1 ? 18 : 1200)
                .putInt(0x534c4631).putInt(id).putInt(1186).putShort((short)index)
                .put((byte)8).put((byte)0).array();
        if (index != 0) { buf[16] = 12; buf[17] = 3; }
        receiver.accept(buf, buf.length, ns);
    }

    @Test public void slowLargeFrameHasTimeToFinishUntilSuccessorArrives() {
        send(3, 0, 0);
        send(3, 0, 13_000_000);
        send(3, 1, 14_000_000);
        send(4, 0x8000, 16_000_000);
        send(5, 0, 32_000_000);
        send(5, 1, 33_000_000);
        receiver.expire(46_000_000);
        assertEquals(1,losses);
        assertEquals(List.of(0,32_000_000),delivered);
    }

    @Test public void fullWindowPreservesCompleteSuccessorsAndBoundsLargeJumps() {
        send(7, 0, 0);
        for (int id = 8; id <= 11; id++) {
            send(id, 0, id);
            send(id, 1, id);
        }
        assertEquals(List.of(8, 9, 10, 11), delivered);
        assertEquals(1, losses);
        send(10000012, 0, 12);
        send(10000012, 1, 13);
        assertEquals(List.of(8, 9, 10, 11, 12), delivered);
        assertEquals(10000001, receiver.lost);
    }

    @Test public void repairsShortTailAndRejectsDuplicatesAcrossWrap() {
        send(-1, 0x8000, 30);
        send(-1, 0, 31);
        send(-1, 1, 32);
        send(0, 1, 33);
        send(0, 0, 34);
        assertEquals(List.of(30,33), delivered);
        assertEquals(1,receiver.repaired);
        assertEquals(0,losses);
    }
}

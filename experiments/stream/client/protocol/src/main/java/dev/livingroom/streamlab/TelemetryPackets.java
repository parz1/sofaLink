package dev.livingroom.streamlab;

import java.nio.ByteBuffer;
import java.util.concurrent.atomic.AtomicLong;

/** UDP packets below the path MTU; only diagnostic/control data passes here. */
final class TelemetryPackets {
    static final int DATAGRAM=1200, HEADER=20, CHUNK=DATAGRAM-HEADER, MAX_MESSAGE=16384;
    private static final AtomicLong sequence=new AtomicLong(System.nanoTime());
    static byte[][] encode(byte[] payload) {
        if(payload.length>MAX_MESSAGE)throw new IllegalArgumentException("Telemetry message too large");
        if(payload.length<=DATAGRAM)return new byte[][]{payload};
        int count=(payload.length+CHUNK-1)/CHUNK;
        long id=sequence.incrementAndGet();
        byte[][] packets=new byte[count][];
        for(int i=0;i<count;i++) {
            int offset=i*CHUNK,length=Math.min(CHUNK,payload.length-offset);
            packets[i]=ByteBuffer.allocate(HEADER+length).putInt(0x534c5431).putLong(id)
                .putShort((short)i).putShort((short)count).putInt(payload.length)
                .put(payload,offset,length).array();
        }
        return packets;
    }
}

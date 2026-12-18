package dev.livingroom.streamlab;

import android.os.ParcelFileDescriptor;
import java.io.IOException;
import java.net.DatagramSocket;
import java.nio.ByteBuffer;

final class DatagramBatch implements AutoCloseable {
    private static final int STRIDE = 1204;
    private final ByteBuffer packets = ByteBuffer.allocateDirect(16 * STRIDE);
    private final byte[] scratch = new byte[STRIDE-2];
    private final ParcelFileDescriptor descriptor;
    private static native int receive(int fd, ByteBuffer packets);

    DatagramBatch(DatagramSocket socket) throws IOException {
        System.loadLibrary("streamaudio");
        descriptor = ParcelFileDescriptor.fromDatagramSocket(socket);
        if (descriptor == null) throw new IOException("Cannot duplicate video socket");
    }

    long drain(FecReceiver receiver) throws IOException {
        int count = receive(descriptor.getFd(), packets);
        long now = System.nanoTime();
        if (count < 0) throw new IOException("UDP receive error "+count);
        if (count == 0) { receiver.expire(now); return 0; }
        for (int i=0;i<count;i++) {
            packets.position(i*STRIDE);
            int length = packets.getShort() & 65535;
            packets.get(scratch,0,length);
            receiver.accept(scratch,length,now);
        }
        return now;
    }

    @Override public void close() throws IOException { descriptor.close(); }
}

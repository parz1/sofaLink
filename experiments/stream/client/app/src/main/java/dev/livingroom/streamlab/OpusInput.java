package dev.livingroom.streamlab;

import java.io.IOException;

/** Owned by one playback worker. The host already compensated encoder lookahead. */
final class OpusInput implements AutoCloseable {
    private long handle;
    private static native long create();
    private static native int unpack(long decoder, byte[] packet, int length, int frames);
    private static native void destroy(long decoder);

    OpusInput() throws IOException {
        System.loadLibrary("streamopus");
        handle = create();
        if (handle == 0) throw new IOException("Cannot create libopus decoder");
    }

    void decode(PcmStream packet) throws IOException {
        int frames = packet.opusMs * 48;
        if (unpack(handle,packet.pcm,packet.length,frames) != frames)
            throw new IOException("Invalid Opus packet");
        packet.length = frames * 4;
    }

    @Override public void close() {
        destroy(handle);
        handle = 0;
    }
}

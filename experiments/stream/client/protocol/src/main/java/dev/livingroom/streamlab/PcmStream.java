package dev.livingroom.streamlab;

import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;

/** One playback worker owns this stream and reuses the current packet until the next read. */
final class PcmStream {
    private final DataInputStream input;
    private final int backlogBytes;
    final byte[] pcm = new byte[65536];
    int length, opusMs;
    private final int sampleRate;
    long mediaNs, videoOffsetNs;

    PcmStream(InputStream source, int sampleRate) {
        // Coalesce header and payload reads. BufferedInputStream.available()
        // includes both prefetched bytes and the socket receive queue.
        input = new DataInputStream(new BufferedInputStream(source, 8192));
        this.sampleRate=sampleRate;
        backlogBytes = sampleRate * 4 * 40 / 1000;
    }

    /** Consume one complete packet. False means drop this packet to bound TCP backlog. */
    boolean read() throws IOException { return read(false); }

    // At connection time the codec and device can take tens of ms to start.
    // Drop stale whole packets before anchoring the device clock. Never wait
    // for another packet just to discover whether this one was stale.
    boolean read(boolean starting) throws IOException {
        return read(starting, 0);
    }

    // Bound the backlog even before a device timestamp exists. An AudioTrack
    // write may stall for ~80 ms on startup. Trimming that burst down to 40 ms
    // can starve the mixer. Tighten in 20 ms steps only with measured surplus.
    boolean readCoordinated(boolean starting, double reserveMs) throws IOException {
        int budgetMs = reserveMs >= 130 ? 40 : reserveMs >= 110 ? 60 : 80;
        return read(starting, budgetMs);
    }

    private boolean read(boolean starting, int budgetMs) throws IOException {
        int magic=input.readInt();
        opusMs=magic==0x4c484f35 ? 5 : magic==0x4c484f41 ? 10 : 0;
        if (opusMs==0 && magic != 0x4c485041) throw new IllegalArgumentException("Invalid audio stream magic");
        length = input.readInt();
        mediaNs = input.readLong();
        videoOffsetNs = input.readLong();
        if (opusMs!=0) {
            if (sampleRate!=48000 || length!=12*opusMs)
                throw new IllegalArgumentException("Invalid Opus record");
        } else if (length < 4 || length > pcm.length || length % 4 != 0)
            throw new IllegalArgumentException("Invalid PCM length");
        input.readFully(pcm, 0, length);
        int queued = input.available();
        int recordBytes = length + 24;
        if (starting) {
            return queued < recordBytes;
        }
        if (budgetMs > 0) {
            // Direct's coordinated source uses fixed-duration records. Include
            // this record, ignore a partial following record and never wait.
            int frames = opusMs == 0 ? length / 4 : sampleRate * opusMs / 1000;
            int limit = Math.max(1, sampleRate * budgetMs / 1000 / frames);
            // Let the device resampler drain short bursts without a splice.
            return queued / recordBytes < limit;
        }
        return queued <= (opusMs == 0 ? backlogBytes : (40 / opusMs) * recordBytes);
    }
}

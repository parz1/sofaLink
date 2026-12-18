package dev.livingroom.streamlab;

/**
 * Worker-owned AudioTrack playback map. Device frame positions advance by the
 * PCM actually accepted, whereas packet timestamps may jump after TCP backlog.
 * A 128-packet history spans 1.28 s at the Direct sender's 10 ms cadence.
 */
final class TrackTimeline {
    private final long[] starts = new long[128];
    private final long[] timestamps = new long[128];
    private final int sampleRate;
    private int cursor, count;
    private long writtenFrames;

    TrackTimeline(int sampleRate) { this.sampleRate = sampleRate; }

    void clear() {
        cursor = count = 0;
        writtenFrames = 0;
    }

    void written(int frames, long mediaNs) {
        if (frames <= 0) return;
        starts[cursor] = writtenFrames;
        timestamps[cursor] = mediaNs;
        writtenFrames += frames;
        cursor = (cursor + 1) % starts.length;
        if (count < starts.length) ++count;
    }

    boolean readyToPlay(int bufferFrames, int prefillMs) {
        return writtenFrames >= Math.min(bufferFrames, sampleRate * prefillMs / 1000);
    }

    private long nanos(long frames) {
        return frames * 1_000_000_000L / sampleRate;
    }

    // Populate the same media/next-span fields as the AAudio timestamp adapter.
    // Playback evidence comes exclusively from AudioTrack.getTimestamp().
    boolean resolve(long position, long[] stamp) {
        if (position < 0 || position > writtenFrames) return false;
        stamp[7] = stamp[8] = 0;
        int index = cursor;
        for (int i = 0; i < count; ++i) {
            int next = index;
            index = (index + starts.length - 1) % starts.length;
            // Walk backwards so the nearest upcoming splice wins.
            if (i > 0) {
                long expected = timestamps[index] + nanos(starts[next] - starts[index]);
                if (timestamps[next] > expected + 5_000_000L) {
                    stamp[7] = timestamps[next];
                    stamp[8] = nanos(starts[next] - position);
                }
            }
            if (position >= starts[index]) {
                stamp[2] = timestamps[index] + nanos(position - starts[index]);
                return true;
            }
        }
        return false;
    }
}

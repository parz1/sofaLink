package dev.livingroom.streamlab;

import java.util.ArrayDeque;

/** Codec-looper only. A Surface callback can lag or never arrive. Only decoder
 * outputs retire input credits. Permit gradual progress on buffered codecs. */
final class DecodeWindow {
    private final ArrayDeque<Long> outstanding = new ArrayDeque<>();
    private static final long ESCAPE_NS = 80_000_000L;
    private final long expandAfterNs;
    private long lastSubmit, fullSince;

    DecodeWindow() { this(0); }
    DecodeWindow(int fps) {
        expandAfterNs = fps > 0 ? 1_500_000_000L / fps : 0;
    }

    boolean available(long now) { return retryNs(now) == 0; }

    long retryNs(long now) {
        if (depth() < 3) return 0;
        // Don't starve a codec holding outputs until more input arrives.
        if (expandAfterNs > 0 && depth() < 5)
            return Math.max(0, expandAfterNs - (now - fullSince));
        return Math.max(0, ESCAPE_NS - (now - lastSubmit));
    }

    void submit(long pts, long now) {
        lastSubmit = now;
        if (depth() == 2) fullSince = now;
        if (depth() >= (expandAfterNs > 0 ? 5 : 3)) outstanding.removeFirst();
        outstanding.addLast(pts);
    }
    int depth() { return outstanding.size(); }
    void output(long pts) {
        // Direct has no B-frames. A missing output must not reserve credit forever.
        if (!outstanding.isEmpty() && outstanding.peekFirst() <= pts) {
            do { outstanding.removeFirst(); }
            while (!outstanding.isEmpty() && outstanding.peekFirst() <= pts);
            fullSince = lastSubmit;
        }
    }
    void clear() { outstanding.clear(); }
}

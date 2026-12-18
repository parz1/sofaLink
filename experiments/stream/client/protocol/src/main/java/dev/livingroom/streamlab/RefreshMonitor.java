package dev.livingroom.streamlab;

/** UI thread. A slow decoder or a 30 Hz display cannot be fixed by a rate vote. */
final class RefreshMonitor {
    private long lastNs, lastTicks, lastDecoded, nextRetryNs;
    private long previousNs, previousTicks, previousDecoded;
    int retries;

    boolean retry(long now, int fps, double hz, long ticks, long decoded) {
        long elapsed = now - lastNs;
        if (lastNs != 0 && elapsed < 500_000_000L) return false;
        long tickDelta = ticks - lastTicks;
        long decodeDelta = decoded - lastDecoded;
        // MediaCodec dispatches in batches. Judge throughput over both
        // intervals, allowing one tick of quantization in each short sample.
        boolean candidate = lastNs != 0 && elapsed < 1_500_000_000L && fps == 60 && hz >= 59
                && decodeDelta * 1e9 >= 45 * elapsed
                && (tickDelta + 1) * 1e9 >= 26 * elapsed
                && (tickDelta - 1) * 1e9 <= 34 * elapsed;
        long span = previousNs + elapsed;
        boolean half = candidate && previousNs > 0
                && (previousDecoded + decodeDelta) * 1e9 >= 50 * span
                && (previousTicks + tickDelta) * 1e9 >= 26 * span
                && (previousTicks + tickDelta) * 1e9 <= 34 * span;
        previousNs = candidate ? elapsed : 0;
        previousTicks = tickDelta;
        previousDecoded = decodeDelta;
        lastNs = now;
        lastTicks = ticks;
        lastDecoded = decoded;
        if (!half || now < nextRetryNs || retries >= 3) return false;
        previousNs = 0;
        nextRetryNs = now + 5_000_000_000L;
        retries++;
        return true;
    }
}

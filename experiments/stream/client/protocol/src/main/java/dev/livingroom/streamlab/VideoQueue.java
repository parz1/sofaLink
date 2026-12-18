package dev.livingroom.streamlab;

import java.util.ArrayDeque;

/** Single decoder consumer. The queue owns compressed buffers until poll transfers ownership. */
final class VideoQueue implements AutoCloseable {
    interface Discard { void record(FrameTiming frame, int reason); }
    static final class Frame {
        final RtpAssembler.AccessUnit data;
        final FrameTiming timing;
        final long deadlineNs;
        long blockedAt;
        boolean missingInput;

        Frame(RtpAssembler.AccessUnit data, FrameTiming timing, long deadlineNs) {
            this.data = data;
            this.timing = timing;
            this.deadlineNs = deadlineNs;
        }
    }

    private final ArrayDeque<Frame> frames = new ArrayDeque<>();
    private final int capacity;
    private final boolean deadlines;
    private final long periodNs;
    private final Discard discard;
    private boolean waiting, reset, closed, started;
    volatile long drops, skips;

    VideoQueue(int capacity, int fps, boolean deadlines, Discard discard) {
        this.capacity = capacity;
        this.deadlines = deadlines;
        this.periodNs = 1_000_000_000L / fps;
        this.discard = discard;
    }

    synchronized void offer(RtpAssembler.AccessUnit unit, FrameTiming timing, long targetNs) {
        timing.queueDepth = frames.size();
        long fallback = timing.receivedNs + Math.max(45_000_000L, 3 * periodNs);
        Frame frame = new Frame(unit, timing, targetNs > 0 ? targetNs : fallback);
        if (closed) { unit.close(); return; }
        if (waiting && !unit.canRestartDecoder()) { drop(frame, 1); return; }
        waiting = false;
        frames.addLast(frame);
        trim(timing.assembledNs);
        if (frames.size() > capacity) {
            while (frames.size() > 1) drop(frames.removeFirst(), 2);
            // Overload alone does not invalidate a running decoder. A clean
            // IDR replaces the missing references without discarding codec state.
            if (!deadlines || !started) reset = true;
            if (!unit.canRestartDecoder()) {
                drop(frames.removeFirst(), 2);
                waiting = true;
            }
        }
        notifyAll();
    }

    // Never sever a reference chain. A queued restart point can replace the entire
    // prefix, including an earlier recovery IDR. Any required reset remains pending.
    private void trim(long now) {
        if (!deadlines || frames.size() < 2) return;
        boolean expired = now > frames.getFirst().deadlineNs;
        if (!expired && frames.size() <= capacity) return;
        Frame restart = null;
        for (Frame f : frames) if (f.data.canRestartDecoder()) restart = f;
        if (restart != null) while (frames.getFirst() != restart) drop(frames.removeFirst(), expired ? 7 : 2);
    }

    synchronized boolean needsKeyframe(long now) {
        return waiting || (deadlines && frames.size() >= 2 && now > frames.getFirst().deadlineNs);
    }

    synchronized void loss() {
        missingFrame();
        reset = true;
    }

    // An absent SLF1 frame never reached the codec. Keep the decoder running
    // until the next independently decodable restart, preserving any prior reset.
    synchronized void missingFrame() {
        while (!frames.isEmpty()) drop(frames.removeFirst(), 4);
        waiting = true;
    }

    synchronized boolean takeReset() {
        if (frames.isEmpty() || !reset) return false;
        reset = false;
        started = false;
        return true;
    }

    synchronized Frame poll(long now) {
        return pollReady(now, true, true);
    }

    // One queue head, one observed blocker at a time. Count credit pressure
    // only when an actual codec input was available. The remainder of the
    // assembly-to-submit interval includes FIFO and codec handler scheduling.
    synchronized Frame pollReady(long now, boolean hasInput, boolean hasCredit) {
        if (reset) return null;
        trim(now);
        Frame head = frames.peekFirst();
        if (head == null) return null;
        if (head.blockedAt != 0) {
            long elapsed = now - head.blockedAt;
            if (head.missingInput) head.timing.noInputNs += elapsed;
            else head.timing.noCreditNs += elapsed;
        }
        if (!hasInput || !hasCredit) {
            head.blockedAt = now;
            head.missingInput = !hasInput;
            return null;
        }
        started = true;
        return frames.removeFirst();
    }

    synchronized boolean hasFrames() { return !frames.isEmpty(); }

    synchronized void awaitFrame() throws InterruptedException {
        if (!closed && frames.isEmpty()) wait(1);
    }

    // Drop bunched late outputs, but never blank the screen just because
    // every frame is late relative to the audio device clock.
    boolean skipOutput(long now, long targetNs, long lastReleaseNs) {
        return tooLate(now, targetNs) && lastReleaseNs != 0 &&
                now - lastReleaseNs < periodNs * 3 / 4;
    }

    boolean tooLate(long now, long targetNs) {
        return targetNs > 0 && now - targetNs > (deadlines ? periodNs : 100_000_000L);
    }

    private void drop(Frame f, int reason) {
        f.data.close();
        drops++;
        if (reason == 7) skips++;
        discard.record(f.timing, reason);
    }

    @Override public synchronized void close() {
        closed = true;
        while (!frames.isEmpty()) frames.removeFirst().data.close();
        notifyAll();
    }
}

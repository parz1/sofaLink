package dev.livingroom.streamlab;

/** AVD AudioTrack experiment. Only the audio worker changes playback rate.
 * The video worker supplies the time remaining until its chosen Surface slot. */
final class PlayoutGovernor {
    // Includes the AVD mixer path. In repeated trials playback broke up
    // around 91 ms even with a 60 ms AudioTrack buffer.
    private static final int BASE_MS = 96;
    private static final long MAX_CORRECTION_NS = 5_000_000_000L;
    private long lastVideo, lastAudio, since = -1, resumeAt, previousUnderruns = -1;
    private long correctedNs;
    private boolean room, active, hasCorrected, waitingForSlot;
    private long stableSince = -1;
    private double average = Double.NaN;
    private final boolean interactive, coordinated;
    private long startupNs;
    private int ratePpm;
    private long refillNs, protectUntil;
    private int targetMs, direction;

    PlayoutGovernor() { this(false); }
    PlayoutGovernor(boolean interactive) { this(interactive, false); }
    PlayoutGovernor(boolean interactive, boolean coordinated) {
        this.interactive = interactive;
        this.coordinated = coordinated;
        reset();
    }

    void video(long now, long request) { video(now, request, 0); }

    synchronized void video(long now, long request, long target) {
        waitingForSlot = target > 0 && request >= target;
        lastVideo = now;
        room = request - now >= 20_000_000L;
        if (!room) since = stableSince = -1;
    }

    synchronized void reset() {
        lastVideo = lastAudio = resumeAt = correctedNs = 0;
        since = previousUnderruns = stableSince = -1;
        average = Double.NaN;
        room = active = hasCorrected = waitingForSlot = false;
        targetMs = interactive ? 98 : BASE_MS;
        startupNs = -1;
        ratePpm = 0;
        refillNs = protectUntil = 0;
        direction = 0;
    }

    synchronized int targetMs() { return targetMs; }

    synchronized int update(long now, double reserveMs, long underruns) {
        if (interactive) {
            long elapsed = lastAudio == 0 ? 0 : now - lastAudio;
            int wanted = balance(now, reserveMs, underruns);
            if (!coordinated) return wanted;
            if (!Double.isFinite(reserveMs) || reserveMs < 80 || (reserveMs < 94 && ratePpm > 0) || now < resumeAt) {
                ratePpm = 0;
            } else {
                // Ramp AudioTrack's resampler in 250 ppm steps. A scheduling
                // stall must not turn into a large instantaneous pitch change.
                int step = (int)Math.min(4, Math.max(0, elapsed / 2_500_000L)) * 250;
                ratePpm += Math.max(-step, Math.min(step, wanted - ratePpm));
            }
            return ratePpm;
        }
        if (active) correctedNs += Math.max(0, now - lastAudio);
        lastAudio = now;
        boolean xrun = previousUnderruns >= 0 && underruns != previousUnderruns;
        previousUnderruns = underruns;
        if (xrun) {
            targetMs = Math.min(BASE_MS + 6, targetMs + 3);
            resumeAt = now + 2_000_000_000L;
        }
        if (!Double.isFinite(reserveMs) || reserveMs < BASE_MS - 4 || now < resumeAt) {
            average = Double.NaN;
            stableSince = -1;
            return stop();
        }
        // Treat startup contention separately. If a correction has already
        // run, retain any extra safety margin for the rest of the stream.
        if (!room || now - lastVideo > 250_000_000L) {
            stableSince = -1;
            return stop();
        }
        if (stableSince < 0) stableSince = now;
        if (!hasCorrected && now - stableSince >= 5_000_000_000L) targetMs = BASE_MS;
        average = Double.isNaN(average) ? reserveMs : average + (reserveMs - average) / 10;
        // Wall time at +0.5% is capped across interruptions. Re-arm only
        // after reaching the reserve target, never on transient clock loss.
        if (average <= targetMs) {
            correctedNs = 0;
            return stop();
        }
        if (correctedNs >= MAX_CORRECTION_NS)
            return stop();
        if (!active && average < targetMs + 4) return stop();
        if (since < 0) since = now;
        active = now - since >= 400_000_000L;
        if (active) hasCorrected = true;
        return active ? 5000 : 0;
    }

    // AVD only. Move toward the middle of a small safety band in either
    // direction. Reserve includes the mixer, so cap both corrections even
    // when the reported device delay never responds to a rate change.
    private int balance(long now, double reserveMs, long underruns) {
        long delta = Math.max(0, now - lastAudio);
        if (active && direction < 0) refillNs += delta;
        if (active && direction > 0) correctedNs += delta;
        lastAudio = now;
        if (previousUnderruns >= 0 && previousUnderruns != underruns) {
            targetMs = 99;
            protectUntil = now + 5_000_000_000L;
            resumeAt = now + 500_000_000L;
        }
        previousUnderruns = underruns;
        // During initial lock use the actual device reserve even before
        // decoder output begins. Keep the drain proportional near the target.
        if (coordinated && Double.isFinite(reserveMs)) {
            if (startupNs < 0) startupNs = now;
            long age = now - startupNs;
            if (age < 3_700_000_000L && now >= protectUntil && reserveMs >= 94) {
                average = Double.isNaN(average) ? reserveMs : average + (reserveMs - average) / 6;
                int requested = (int)Math.round((average - targetMs) * 10) * 250;
                if (average <= targetMs + 0.75) requested = 0;
                since = -1;
                active = requested > 0;
                direction = active ? 1 : 0;
                return Math.min(25_000, requested);
            }
        }
        if (!room || now - lastVideo > 250_000_000L || !Double.isFinite(reserveMs)
                || reserveMs < 80 || now < resumeAt) {
            stableSince = -1;
            average = Double.NaN;
            return stop();
        }
        // Do not chase a single boundary crossing or oscillate between
        // adjacent VSYNC slots. Latch the lower target until a real xrun.
        if (waitingForSlot && now >= protectUntil) {
            if (stableSince < 0) stableSince = now;
            if (now - stableSince >= 350_000_000L) targetMs = BASE_MS;
        } else {
            stableSince = -1;
        }
        average = Double.isNaN(average) ? reserveMs : average + (reserveMs - average) / 12;
        if (average >= targetMs) refillNs = 0;
        if (average <= targetMs) correctedNs = 0;
        // A request beyond the audio target can be just across the phase
        // boundary. Drain a small surplus sooner to reach the preceding slot.
        double lower = targetMs - (active && direction < 0 ? 0 : 1.5);
        double upper = targetMs + (active && direction > 0 ? 0 : waitingForSlot ? 0.75 : 3);
        int desired = average < lower ? -1 : average > upper ? 1 : 0;
        if (desired == 0 || (desired < 0 && refillNs >= 3_000_000_000L)
                || (desired > 0 && (correctedNs >= MAX_CORRECTION_NS || reserveMs < 94)))
            return stop();
        if (direction != desired || since < 0) {
            direction = desired;
            since = now;
            active = false;
        }
        if (now - since < 250_000_000L) return 0;
        active = true;
        return direction < 0 ? -2500 : 5000;
    }

    private int stop() {
        since = -1;
        active = false;
        return 0;
    }
}

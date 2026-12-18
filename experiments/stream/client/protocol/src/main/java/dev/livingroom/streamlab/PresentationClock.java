package dev.livingroom.streamlab;

/** Public VSYNC phase scheduling. Codec render notifications are not a display clock. */
final class PresentationClock {
    private static final int CONFIRM_FRAMES = 8;
    private int earlyCount, normalCount, bridged;
    private long audioEpochNs, audioObservedNs;
    private long lastRequest, extraSlot, previousSlot, previousTarget;
    private long periodNs,phaseNs,lastObservedNs;
    PresentationClock(double refreshHz){setRefreshRate(refreshHz);}
    synchronized void setRefreshRate(double hz){periodNs=Double.isFinite(hz) && hz>=1 && hz<=240?Math.round(1000000000.0/hz):0;reset();}
    synchronized void reset() {
        audioEpochNs = audioObservedNs = 0;
        previousSlot = previousTarget = 0;
        phaseNs = lastObservedNs = lastRequest = extraSlot = 0;
        earlyCount = normalCount = bridged = 0;
    }

    // Codec reports may arrive in batches or run late relative to the compositor.
    // Use the reported time only to detect persistent early delivery. Never
    // advance video on late reports, and never learn from callback dispatch time.
    synchronized void rendered(long requested, long presented, long observed) {
        if (periodNs == 0 || requested <= lastRequest || presented <= 0
                || observed < presented || observed - presented > 250_000_000L) return;
        lastRequest = requested;
        long early = requested - presented;
        if (early > 3 * periodNs || early < -3 * periodNs) return;
        if (early > periodNs * 3 / 5) {
            normalCount = 0;
            if (earlyCount < CONFIRM_FRAMES && ++earlyCount == CONFIRM_FRAMES) extraSlot = periodNs;
        } else {
            earlyCount = 0;
            if (normalCount < CONFIRM_FRAMES && ++normalCount == CONFIRM_FRAMES) extraSlot = 0;
        }
    }
    synchronized void vsync(long frameTime,long appOffset,long observed) {
        if(periodNs==0 || frameTime<=0 || appOffset<0 || appOffset>=periodNs || observed<frameTime || observed-frameTime>periodNs*2)return;
        phaseNs=frameTime-appOffset;lastObservedNs=observed;
    }
    private boolean fresh(long now) {
        return periodNs != 0 && lastObservedNs != 0 && now >= lastObservedNs
                && now - lastObservedNs <= periodNs * 4;
    }

    record Feedback(long observedNs, long requestOriginNs, long audioOriginNs) {}

    // A decoder callback can publish a newer audio target while UI stats are
    // collected. Take the sample time under the same lock as both origins.
    synchronized Feedback feedback(java.util.function.LongSupplier clock) {
        long now = clock.getAsLong();
        return new Feedback(now, requestOrigin(now), audioOrigin(now));
    }

    // The host and the local scheduler must use the same request grid.
    synchronized long requestOrigin(long now) {
        return fresh(now) ? phaseNs - periodNs / 20 : 0;
    }

    // Experimental game policy: choose the first phase-aligned request in
    // budget. The display can still present earlier, so the benchmark checks
    // the fence against the original, unmodified device audio target.
    synchronized long pacedRequest(long audioTarget, long now) {
        return pacedRequest(audioTarget, now, 11_000_000L);
    }

    private long pacedRequest(long audioTarget, long now, long lead) {
        if (!fresh(now)) return Math.max(now, audioTarget);
        long earliest = audioTarget - lead;
        long origin = requestOrigin(now);
        long slots = Math.floorDiv(earliest - origin + periodNs - 1, periodNs);
        return Math.max(now, origin + slots * periodNs);
    }

    // Hold a one-slot cadence through sub-millisecond clock jitter. Only
    // bridge a repeated slot at matching video/display rates. A real clock
    // step, a late frame or stale VSYNC immediately returns to audio pacing.
    synchronized long coupledRequest(long audioTarget, long now) {
        return bridge(audioTarget, now, pacedRequest(audioTarget, now), 6_500_000L, false);
    }

    synchronized long interactiveRequest(long audioTarget, long now) {
        // Reserve the rest of the 25 ms A/V budget for early Surface presentation.
        return bridge(audioTarget, now, pacedRequest(audioTarget, now, 12_500_000L), 5_200_000L, false);
    }

    // Coordinated synthetic streams use a zero-based 90 kHz video timeline.
    // Send the local time of media zero, independent of the chosen display slot.
    synchronized long coordinatedRequest(long audioTarget, long now, long rtp) {
        audioEpochNs = audioTarget - (rtp * 100_000L + 4) / 9;
        audioObservedNs = now;
        return coordinatedRequest(audioTarget, now);
    }

    synchronized long audioOrigin(long now) {
        return fresh(now) && audioObservedNs != 0 && now >= audioObservedNs
                && now - audioObservedNs <= periodNs * 4 ? audioEpochNs : 0;
    }

    synchronized long coordinatedRequest(long audioTarget, long now) {
        return bridge(audioTarget, now, pacedRequest(audioTarget, now, 12_500_000L), 5_200_000L, true);
    }

    private long bridge(long audioTarget, long now, long slot, long latest, boolean coordinated) {
        if (!fresh(now) || slot <= now) {
            bridged = 0;
            previousSlot = previousTarget = 0;
            return slot;
        }
        if (previousSlot > 0 && Math.abs(slot - previousSlot) <= 1_000_000L
                && Math.abs(audioTarget - previousTarget - periodNs) <= 1_000_000L
                && slot + periodNs - audioTarget <= latest
                && (!coordinated || bridged < 3)) {
            // Once the earlier slot remains eligible, allow one repeated
            // request rather than preserving an extra refresh indefinitely.
            if (coordinated) bridged++;
            slot += periodNs;
        } else {
            bridged = 0;
        }
        previousSlot = slot;
        previousTarget = audioTarget;
        return slot;
    }

    synchronized long request(long audioTarget,long now,boolean align) {
        if(!align || !fresh(now))return audioTarget;
        long slot=phaseNs+Math.round((audioTarget-phaseNs)/(double)periodNs)*periodNs;
        // Small phase-derived margin avoids rounding a fence timestamp into the next slot.
        // Keep the audio target intact for diagnostics. Only future slots can
        // receive a single refresh of protection against early presentation.
        return Math.max(now, slot - periodNs / 20 + (audioTarget > now ? extraSlot : 0));
    }
}

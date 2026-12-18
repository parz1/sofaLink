package dev.livingroom.streamlab;

/** Publish one coherent mapping from actual device playback to media time. */
final class AudioClock {
    /**
     * AVD-only trial for a persistently overfilled AudioTrack. The timestamp
     * includes mixer delay, so never assume all of the estimate is drainable.
     * Stop after at most 25 ms of attempted correction until the reserve falls.
     */
    static final class CatchUp {
        private long since = -1, started = -1, resumeAt, previousUnderruns = -1;
        private double average = Double.NaN;
        private boolean exhausted;

        void reset() {
            since = started = previousUnderruns = -1;
            average = Double.NaN;
            resumeAt = 0;
            exhausted = false;
        }

        int update(long now, double bufferedMs, long underruns) {
            boolean xrun = previousUnderruns >= 0 && underruns != previousUnderruns;
            previousUnderruns = underruns;
            if (xrun || !Double.isFinite(bufferedMs) || bufferedMs < 85) {
                since = started = -1;
                average = Double.NaN;
                if (xrun) resumeAt = now + 2_000_000_000L;
                return 0;
            }
            if (now < resumeAt) return 0;
            average = Double.isNaN(average) ? bufferedMs : average + (bufferedMs - average) / 10;
            if (average <= 96) {
                since = started = -1;
                exhausted = false;
            } else if (started >= 0) {
                if (now - started < 5_000_000_000L) return 5000;
                started = -1;
                exhausted = true;
            } else if (average < 100) {
                since = -1;
            } else if (!exhausted) {
                if (since < 0) since = now;
                if (now - since >= 400_000_000L) {
                    started = now;
                    return 5000;
                }
            }
            return 0;
        }
    }

    /** One budget per player, retained across flushes and output replacements. */
    static final class Startup {
        private int reopens;

        boolean needsReopen(long writtenFrames, int sampleRate, long firstOrLastTimestampNs) {
            if (firstOrLastTimestampNs != 0 || writtenFrames < sampleRate) return false;
            if (reopens >= 2) {
                throw new IllegalStateException("AAudio playback clock unavailable after reopen");
            }
            reopens++;
            return true;
        }
    }
    private static final long FRESH_NS=500000000L;
    // AAudio and mapped AudioTrack can bridge short forward skips. The
    // single-anchor fallback must restart whenever its mapping changes.
    static boolean requiresFlush(long expected, long media, boolean segmented) {
        if (expected < 0) return false;
        long gap = media - expected;
        return gap < -5_000_000L || gap >= FRESH_NS || (!segmented && gap > 5_000_000L);
    }

    private static final long WRAP_NS=(1L<<32)*1000000000L/90000;
    private static final class Sample {
        final long media, local, observed, offset, nextMedia, lead;

        Sample(long media, long local, long observed, long offset, long nextMedia, long lead) {
            this.media = media;
            this.local = local;
            this.observed = observed;
            this.offset = offset;
            this.nextMedia = nextMedia;
            this.lead = lead;
        }

        long target(long videoMedia) {
            // Only predict the new span for video at or beyond its first sample.
            // For a skip, cap targets inside the absent interval at the splice.
            long original = local + videoMedia - media;
            if (lead <= 0 || lead >= FRESH_NS || nextMedia < media) return original;
            long boundary = local + lead;
            return videoMedia >= nextMedia ? boundary + videoMedia - nextMedia
                                           : Math.min(original, boundary);
        }
    }
    private volatile Sample sample;
    void reset(){sample=null;}
    boolean update(long media,long local,long observed,long offset) {
        return update(media, local, observed, offset, 0, 0);
    }
    boolean update(long media, long local, long observed, long offset, long nextMedia, long lead) {
        if (media < 0 || local <= 0 || observed <= 0 || local > observed + 100_000_000L
                || observed - local > FRESH_NS) return false;
        Sample previous=sample;
        if(previous!=null && (local<previous.local || media<previous.media))return false;
        sample=new Sample(media,local,observed,offset,nextMedia,lead);return true;
    }
    long target(long rtp,long now) {
        Sample s=sample;
        if(s==null || now<s.observed || now-s.observed>FRESH_NS || now-s.local>FRESH_NS)return 0;
        long media=(rtp&0xffffffffL)*1000000000L/90000+s.offset;
        while(media-s.media>WRAP_NS/2)media-=WRAP_NS;
        while(s.media-media>WRAP_NS/2)media+=WRAP_NS;
        return s.target(media);
    }
}

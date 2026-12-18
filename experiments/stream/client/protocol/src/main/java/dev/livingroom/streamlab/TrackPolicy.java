package dev.livingroom.streamlab;

/** Explicit AudioTrack paths. A null selection lets the caller try AAudio first. */
enum TrackPolicy {
    FALLBACK("audiotrack", 20, false, 0),
    LINEAR_40("audiotrack-40", 40, false, 0),
    LINEAR_60("audiotrack-60", 60, false, 0),
    LIVE("audiotrack-live", 40, true, 0),
    RESERVE("audiotrack-live-60", 60, true, 0),
    PRIME("audiotrack-prime", 60, true, 40),
    GAME("audiotrack-game", 60, true, 20),
    INTERACTIVE("audiotrack-interactive", 60, true, 20),
    COUPLED("audiotrack-coupled", 60, true, 20),
    TUNED("audiotrack-tuned", 60, true, 20);

    private final String selection;
    final int bufferMs, prefillMs;
    final boolean mapped;

    TrackPolicy(String selection, int bufferMs, boolean mapped, int prefillMs) {
        this.selection = selection;
        this.bufferMs = bufferMs;
        this.mapped = mapped;
        this.prefillMs = prefillMs;
    }

    static TrackPolicy select(String selection) {
        for (TrackPolicy policy : values())
            if (policy.selection.equals(selection)) return policy;
        return null;
    }
}

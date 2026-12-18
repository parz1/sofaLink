package dev.livingroom.streamlab;
public final class AudioClockTest {
    @org.junit.Test
    public void catchUpNeedsPersistentSurplusAndStopsOnStarvation() {
        AudioClock.CatchUp rate = new AudioClock.CatchUp();
        for (int i = 0; i < 40; i++)
            check(rate.update(i * 10_000_000L, 112, 0) == 0, "transient startup");
        check(rate.update(400_000_000L, 112, 0) == 5000, "bounded 0.5 percent catch-up");
        check(rate.update(410_000_000L, 112, 1) == 0, "stop on underrun");
        check(rate.update(420_000_000L, 112, 1) == 0, "cooldown");
        for (int i = 43; i <= 300; i++) rate.update(i * 10_000_000L, 110, 1);
        check(rate.update(3_010_000_000L, 110, 1) == 5000, "recovered");
        check(rate.update(3_020_000_000L, 80, 1) == 0, "low buffer");
        rate.reset();
        for (int i = 0; i < 60; i++) rate.update(i * 10_000_000L, 110, 1);
        check(rate.update(600_000_000L, Double.NaN, 1) == 0, "no valid timestamp");
        rate.reset();
        for (int i = 0; i < 600; i++) rate.update(i * 10_000_000L, 110, 0);
        check(rate.update(6_000_000_000L, 110, 0) == 0, "never chase a permanent device offset");
        rate.reset();
        for (int i = 0; i < 100; i++) rate.update(i * 10_000_000L, i < 50 ? 108 : 95, 0);
        check(rate.update(1_000_000_000L, 95, 0) == 0, "stop once reserve is normal");
    }

    @org.junit.Test
    public void trackPolicyKeepsTheDeviceBufferSeparateFromStartup() {
        TrackPolicy plan = TrackPolicy.select("audiotrack-game");
        check(plan.bufferMs == 60 && plan.prefillMs == 20 && plan.mapped, "short startup");
        check(TrackPolicy.select("audiotrack-prime").prefillMs == 40, "two burst control");
        check(TrackPolicy.select("audiotrack-live-60").prefillMs == 0, "unprimed control");
        check(TrackPolicy.select("aaudio") == null && TrackPolicy.select(null) == null, "native selection");
        check(!TrackPolicy.select("audiotrack-40").mapped, "linear control");
        TrackTimeline map = new TrackTimeline(44100);
        map.written(882, 0);
        check(map.readyToPlay(2646, plan.prefillMs), "20 ms at 44.1 kHz");
        check(!map.readyToPlay(2646, 40), "40 ms requires more audio");
    }

    @org.junit.Test
    public void primeOnlyWithAcceptedAudio() {
        TrackTimeline map = new TrackTimeline(48000);
        check(!map.readyToPlay(2880, 40), "no silent startup");
        map.written(1919, 0);
        check(!map.readyToPlay(2880, 40), "two mixer bursts needed");
        map.written(1, 39_979_166);
        check(map.readyToPlay(2880, 40), "start at 40 ms, keep one burst free");
        map.clear();
        check(!map.readyToPlay(2880, 40), "flush reprimes");
        map.written(960, 0);
        check(map.readyToPlay(960, 40), "clamped device cannot hold two bursts");
    }

    @org.junit.Test
    public void trackFollowsAcceptedPcmAcrossPacketLoss() {
        TrackTimeline timeline = new TrackTimeline(48000);
        long[] stamp = new long[9];
        check(!timeline.resolve(0, stamp), "no queued media");
        timeline.written(480, 1_000_000_000L);
        timeline.written(480, 1_040_000_000L);
        check(timeline.resolve(240, stamp) && stamp[2] == 1_005_000_000L, "playback still in first packet");
        check(stamp[7] == 1_040_000_000L && stamp[8] == 5_000_000L, "pending media jump");
        AudioClock clock = new AudioClock();
        check(clock.update(stamp[2], 2_000_000_000L, 2_001_000_000L, 0, stamp[7], stamp[8]), "device proof");
        check(clock.target(94_500, 2_001_000_000L) == 2_015_000_000L, "video skips the missing 30ms");
        check(timeline.resolve(480, stamp) && stamp[2] == 1_040_000_000L && stamp[8] == 0, "new span");
        check(!timeline.resolve(961, stamp), "never claim unwritten media");
        timeline.written(480, 1_090_000_000L);
        check(timeline.resolve(240, stamp) && stamp[7] == 1_040_000_000L, "nearest queued splice");
        check(timeline.resolve(480, stamp) && stamp[7] == 1_090_000_000L, "advance to next splice");
        timeline.clear();
        check(!timeline.resolve(480, stamp), "flush drops old positions");
        for (int i = 0; i < 500; ++i) timeline.written(480, i * 10_000_000L);
        check(timeline.resolve(239_760, stamp) && stamp[2] == 4_995_000_000L, "long playback");
        check(!timeline.resolve(0, stamp), "expired timestamps rejected");
    }

    static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
    @org.junit.Test
    public void verify(){
        AudioClock c=new AudioClock();
        check(c.target(90000,1000000000L)==0,"uninitialized");
        check(c.update(1000000000L,2000000000L,2010000000L,0),"first mapping");
        check(c.target(90900,2020000000L)==2010000000L,"media delta mapped to actual device time");
        check(!c.update(900000000L,2010000000L,2020000000L,0),"backwards media rejected");
        check(!c.update(1010000000L,1990000000L,2020000000L,0),"backwards timestamp rejected");
        check(c.target(90000,2510000001L)==0,"device timestamp expires even if observed recently");
        c.reset();check(c.target(90000,2020000000L)==0,"reset removes old anchor");
        long wrap=(1L<<32)*1000000000L/90000;
        check(c.update(wrap+1000000000L,3000000000L,3010000000L,0),"reanchor after device silence");
        check(c.target(90000,3020000000L)==3000000000L,"RTP wrap");
        check(!c.update(1,4000000000L,3000000000L,0),"implausible future device time");
        // Short forward gaps keep the native device running. A fallback track
        // only has one linear time base and must reset on any discontinuity.
        check(!AudioClock.requiresFlush(0,5000000L,false),"allow packet timestamp jitter");
        check(!AudioClock.requiresFlush(0,80000000L,true),"native skips queued network loss");
        check(AudioClock.requiresFlush(0,80000000L,false),"linear fallback must reanchor");
        check(AudioClock.requiresFlush(10000000L,0,true),"rewind starts a new epoch");
        check(AudioClock.requiresFlush(0,500000000L,true),"long interruption invalidates clock");
        c.reset();
        check(!c.update(0,1000000000L,1600000000L,0),"expired stamp cannot prove playback");
        // Device position is 10 ms before a 30 ms media skip in queued output.
        check(c.update(1000000000L,2000000000L,2010000000L,0,1040000000L,10000000L),"pending gap");
        check(c.target(90450,2010000000L)==2005000000L,"earlier video keeps the original anchor");
        check(c.target(94500,2010000000L)==2020000000L,"later video skips the missing PCM");
        check(c.target(94500,2510000000L)==0,"future PCM never extends device timestamp lifetime");
        c.reset();
        check(c.update(1000000000L,2000000000L,2010000000L,0,1010000000L,30000000L),"queued silence");
        check(c.target(91800,2010000000L)==2040000000L,"inserted silence delays future video");
        AudioClock.Startup startup=new AudioClock.Startup();
        check(!startup.needsReopen(47999,48000,0),"allow one second to prime");
        check(!startup.needsReopen(48000,48000,2000000000L),"timestamp proves the clock started");
        check(startup.needsReopen(48000,48000,0),"missing clock after flush");
        check(c.target(90000,4000000000L)==0,"writes cannot replace expired device time");
        check(startup.needsReopen(44100,44100,0),"honor sample rate after reopen");
        try {
            startup.needsReopen(48000,48000,0);
            throw new AssertionError("must cap clock recovery attempts");
        } catch(IllegalStateException expected) {}
        System.out.println("Audio clock checks PASS");
    }
}

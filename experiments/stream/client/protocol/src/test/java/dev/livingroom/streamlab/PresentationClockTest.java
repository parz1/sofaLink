package dev.livingroom.streamlab;
public final class PresentationClockTest {
    @org.junit.Test public void feedbackTakesTheTimeAfterEnteringTheClockLock() {
        PresentationClock clock = new PresentationClock(60);
        long statsStart = 5_000_000_000L;
        clock.vsync(statsStart, 0, statsStart);
        // The decoder publishes a frame while the UI thread is collecting other statistics.
        clock.coordinatedRequest(statsStart + 88_841_000L, statsStart + 1_000_000L, 450_000L);
        PresentationClock.Feedback sample = clock.feedback(() -> {
            check(Thread.holdsLock(clock), "sample time under lock");
            return statsStart + 2_000_000L;
        });
        check(sample.requestOriginNs() > 0 && sample.audioOriginNs() == 88_841_000L,
                "same snapshot includes the concurrent frame");
    }

    @org.junit.Test public void audioPhaseFeedbackTracksTheUnmodifiedTargetAndExpires() {
        PresentationClock clock = new PresentationClock(60);
        long now = 5_000_000_000L;
        clock.vsync(now, 0, now);
        // RTP=450000 at 90 kHz. Draw epoch is local time zero in this fixture.
        long target = now + 88_841_000L;
        long slot = clock.coordinatedRequest(target, now, 450_000L);
        check(clock.audioOrigin(now) == 88_841_000L, "feedback uses audio, not snapped request");
        check(slot >= target - 12_500_000L, "audio lead stays bounded");
        check(clock.audioOrigin(now + 75_000_000L) == 0, "expired target");
        clock.coordinatedRequest(target, now, 450_000L);
        clock.reset();
        check(clock.audioOrigin(now) == 0, "flush removes the audio estimate");
    }

    @org.junit.Test public void coordinatedCaptureDoesNotHoldAnExtraRefreshAsAudioCatchesUp() {
        // Captured 85 ms trial. The original request was 4.092 ms after audio;
        // the target moved 0.122 ms earlier, then the lead stayed in budget.
        PresentationClock clock = new PresentationClock(60);
        long now = 1_000_000_000L, period = 16_666_667L;
        long slot = now + 3 * period - period / 20;
        long[] lag = {4_092_000, 4_214_000, 4_214_000, 4_319_000, 4_444_000};
        for (int i = 0; i < lag.length; i++) {
            clock.vsync(now, 0, now);
            long expected = i < 4 ? slot : slot - period;
            check(clock.coordinatedRequest(slot - lag[i], now) == expected, "bounded jitter bridge " + i);
            slot += period;
            now += period;
        }
    }

    @org.junit.Test public void phaseFeedbackFollowsSurfaceRequestsAndExpires() {
        PresentationClock clock = new PresentationClock(60);
        long now = 1_000_000_000L;
        clock.vsync(now, 2_000_000L, now);
        check(clock.requestOrigin(now) == 997_166_667L, "subtract app offset and Surface margin");
        check(clock.requestOrigin(now + 100_000_000L) == 0, "no stale feedback");
        clock.setRefreshRate(59.94);
        check(clock.requestOrigin(now) == 0, "mode change invalidates phase");
    }

    @org.junit.Test public void interactiveUsesEarlierSlotButHonorsStaleAudioAndLateOutput() {
        PresentationClock clock = new PresentationClock(60);
        long now = 1_000_000_000L, period = 16_666_667L;
        long slot = now + 3 * period - period / 20;
        clock.vsync(now, 0, now);
        check(clock.interactiveRequest(slot + 12_000_000L, now) == slot, "eligible slot");
        check(clock.interactiveRequest(slot + period + 13_500_000L, now) > slot + period, "limit lead");
        check(clock.interactiveRequest(now - period, now) == now, "late frame");
        check(clock.interactiveRequest(now + 150_000_000L, now + 100_000_000L) == now + 150_000_000L, "stale phase");
        check(TrackPolicy.select("audiotrack-interactive").bufferMs == 60, "keep capacity");
    }

    static void check(boolean value,String reason){if(!value)throw new AssertionError(reason);}
    @org.junit.Test
    public void coupledSlotsRejectBoundaryJitterAndReleaseOnDiscontinuity() {
        PresentationClock clock = new PresentationClock(60);
        long now = 1_000_000_000L, period = 16_666_667L;
        clock.vsync(now, 0, now);
        long slot = now + 3 * period - period / 20;
        // Just over the 11 ms boundary, then just under it. Plain ceiling
        // would pick the same slot twice despite distinct 60 Hz frames.
        check(clock.coupledRequest(slot + 11_100_000L, now) == slot + period, "start");
        check(clock.coupledRequest(slot + period + 10_900_000L, now) == slot + 2 * period, "steady cadence");
        check(clock.coupledRequest(slot + 2 * period + 5_000_000L, now) == slot + 2 * period, "do not accumulate delay");
        clock.reset();
        check(clock.coupledRequest(now + 10, now) == now + 10, "reset");
        clock.vsync(now, 0, now);
        check(clock.coupledRequest(now - 1, now) == now, "late frame");
    }

    @org.junit.Test
    public void pacedSlotIsBoundedByOriginalAudioTarget() {
        PresentationClock clock = new PresentationClock(60);
        long now = 1_000_000_000L, period = 16_666_667L;
        check(clock.pacedRequest(now + 50_000_000L, now) == now + 50_000_000L, "no phase");
        clock.vsync(now, 0, now);
        check(clock.pacedRequest(now + 59_000_000L, now) == now + 3 * period - period / 20,
              "take earlier eligible slot");
        check(clock.pacedRequest(now + 64_000_000L, now) == now + 4 * period - period / 20,
              "skip slot beyond lead budget");
        check(clock.pacedRequest(now - 10, now) == now, "late output cannot be requested in past");
        check(clock.pacedRequest(now + 200_000_000L, now + 99_000_000L) == now + 200_000_000L,
              "stale phase restores audio target");
    }

    @org.junit.Test
    public void verify() {
        PresentationClock clock=new PresentationClock(60);
        long now=1000000000L;
        check(clock.request(now+100000000,now,true)==now+100000000,"uncalibrated preserves audio target");
        clock.vsync(now,2000000,now);
        long audio=now+70000000;
        check(Math.abs(clock.request(audio,now,true)-audio)<10000000,"nearest phase bounded by half refresh plus margin");
        check(clock.request(audio,now,false)==audio,"baseline exact");
        check(clock.request(now+1000000,now,true)==now,"never asks to render before decoding");
        check(clock.request(audio,now+2000000000L,true)==audio,"stale fallback");
        clock.setRefreshRate(120);check(clock.request(audio,now,true)==audio,"display change invalidates phase");
        clock.vsync(now,2000000,now);clock.reset();check(clock.request(audio,now,true)==audio,"flush invalidates phase");
        for(double hz:new double[]{30,59.94,60,120,144}) {
            PresentationClock varied=new PresentationClock(hz);
            long period=Math.round(1e9/hz);
            varied.vsync(now,2000000,now);
            for(int i=1;i<=200;i++) {
                long target=now+i*period/100;
                long request=varied.request(target,now,true);
                check(request>=now && Math.abs(request-target)<=period*.551,"bounded scheduling across refresh rates");
            }
        }
        PresentationClock early = new PresentationClock(60);
        early.vsync(now, 2000000, now);
        long original = early.request(audio, now, true);
        long period = Math.round(1e9 / 60);
        for (int i = 0; i < 8; i++) {
            long request = original + i * period;
            early.rendered(request, request - period, request + period);
            if (i < 7) check(early.request(audio, now, true) == original, "ignore transient early renders");
        }
        check(early.request(audio, now, true) == original + period, "sustained early delivery gets one slot");
        check(early.request(audio, now, false) == audio, "timed mode remains exact");
        check(early.request(audio, now + 500000000, true) == audio, "stale phase disables adjustment");
        for (int i = 8; i < 16; i++) {
            long request = original + i * period;
            early.rendered(request, request + period, request + 2 * period);
        }
        check(early.request(audio, now, true) == original, "late reports never pull video forward");
        early.reset();
        early.vsync(now, 2000000, now);
        for (int i = 0; i < 10; i++)
            early.rendered(original, original - period, original + 1000000000);
        check(early.request(audio, now, true) == original, "ignore stale batches");
        PresentationClock invalid=new PresentationClock(Double.NaN);
        invalid.vsync(now,0,now);check(invalid.request(audio,now,true)==audio,"unknown display fallback");
        PresentationClock invalidPhase=new PresentationClock(60);
        invalidPhase.vsync(now,20000000,now);check(invalidPhase.request(audio,now,true)==audio,"invalid app offset fallback");
        invalidPhase.vsync(now,0,now+100000000);check(invalidPhase.request(audio,now+100000000,true)==audio,"delayed observation fallback");
        System.out.println("Presentation VSYNC / audio authority / bounded phase checks PASS");
    }
}

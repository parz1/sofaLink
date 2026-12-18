package dev.livingroom.streamlab;

import static org.junit.Assert.*;
import org.junit.Test;

public class PlayoutGovernorTest {
    private final PlayoutGovernor governor = new PlayoutGovernor();
    private long now = 1_000_000_000L;

    private int tick(double reserve, int slackMs, long underruns) {
        now += 10_000_000L;
        governor.video(now, now + slackMs * 1_000_000L);
        return governor.update(now, reserve, underruns);
    }

    @Test public void coordinatedStartupDrainsSurplusSmoothlyAndStops() {
        for (double initial : new double[]{114.5, 140, 165}) {
            PlayoutGovernor c = new PlayoutGovernor(true, true);
            double reserve = initial;
            int rate = 0;
            for (int i = 0; i < 400; i++) {
                now += 10_000_000L;
                int next = c.update(now, reserve, 0);
                assertTrue("bounded sample rate", next >= -2500 && next <= 25000);
                assertTrue("no abrupt jump", Math.abs(next - rate) <= 1000);
                rate = next;
                // Source produces 10 ms while the device resamples at the commanded rate.
                reserve -= 10.0 * rate / 1_000_000;
                assertTrue("mixer reserve", reserve > 94);
            }
            assertEquals(98, reserve, 2.0);
            c.reset();
            for (int i = 0; i < 50; i++) rate = c.update(now += 10_000_000L, 140, 0);
            assertTrue(rate > 0);
            assertEquals(0, c.update(now += 10_000_000L, Double.NaN, 0));
            assertEquals(0, c.update(now += 10_000_000L, 140, 1));
        }
    }

    @Test public void coordinatedRateTapersAfterStartupEvenWithStuckReserve() {
        PlayoutGovernor c = new PlayoutGovernor(true, true);
        int prior = 0;
        for (int i = 0; i < 1200; i++) {
            now += 5_000_000L;
            c.video(now, now + 50_000_000L);
            int rate = c.update(now, 145, 0);
            assertTrue(Math.abs(rate - prior) <= 500);
            if (i >= 850) assertTrue(rate <= 5000);
            prior = rate;
        }
        assertEquals(0, prior);
        c.reset();
        assertEquals(0, c.update(now += 5_000_000L, 98, 0));
    }

    @Test public void interactiveRestoresReserveWithoutRunningSlowIndefinitely() {
        PlayoutGovernor control = new PlayoutGovernor(true);
        int slow = 0;
        for (int i = 0; i < 600; i++) {
            now += 10_000_000L;
            control.video(now, now + 48_000_000L);
            if (control.update(now, 94, 1) < 0) slow++;
        }
        assertTrue(slow >= 100 && slow <= 300);
        assertEquals(0, control.update(now + 1, 94, 1));
        control.reset();
        for (int i = 0; i < 40; i++) {
            now += 10_000_000L;
            control.video(now, now + 48_000_000L);
            control.update(now, 94, 0);
        }
        assertEquals(-2500, control.update(now + 1, 94, 0));
        assertEquals(0, control.update(now + 2, Double.NaN, 0));
        assertEquals(0, control.update(now + 3, 94, 1));
        assertEquals(0, control.update(now + 300_000_000L, 94, 1));
    }

    @Test public void persistentBoundaryCanUseTwoMsOfSpareReserveButBacksOffAfterUnderrun() {
        PlayoutGovernor control = new PlayoutGovernor(true);
        int rate = 0;
        for (int i = 0; i < 80; i++) {
            now += 10_000_000L;
            control.video(now, now + 51_000_000L, now + 50_000_000L);
            rate = control.update(now, 98, 0);
        }
        assertEquals(5000, rate);
        assertEquals(96, control.targetMs());
        for (int i = 0; i < 250; i++) {
            now += 10_000_000L;
            control.video(now, now + 51_000_000L, now + 50_000_000L);
            assertEquals(0, control.update(now, 98, 1));
        }
        assertEquals(99, control.targetMs());
    }

    @Test public void shiftPhaseOnlyWhenThereIsAudioHeadroomAndVideoWouldWait() {
        for (int leadMs : new int[]{-4, 7}) {
            PlayoutGovernor control = new PlayoutGovernor(true);
            int rate = 0;
            for (int i = 0; i < 60; i++) {
                now += 10_000_000L;
                control.video(now, now + 50_000_000L, now + (50 + leadMs) * 1_000_000L);
                rate = control.update(now, 100, 0);
            }
            assertEquals(leadMs < 0 ? 5000 : 0, rate);
            assertEquals(0, control.update(now + 1, 90, 0));
        }
    }

    @Test public void surplusRequiresTimeAndRoomBeforeVsync() {
        for (int i = 0; i < 60; i++) assertEquals(0, tick(106, 6, 0));
        for (int i = 0; i < 30; i++) assertEquals(0, tick(106, 41, 0));
        for (int i = 0; i < 30; i++) tick(106, 41, 0);
        assertEquals(5000, tick(106, 41, 0));
        assertEquals(0, tick(106, 5, 0));
    }

    @Test public void stopOnStallOrStarvationAndBackOffAfterXrun() {
        for (int i = 0; i < 60; i++) tick(106, 40, 0);
        assertEquals(5000, tick(98, 40, 0));
        assertEquals(0, governor.update(now + 260_000_000L, 98, 0));
        now += 260_000_000L;
        for (int i = 0; i < 60; i++) tick(106, 40, 0);
        assertEquals(0, tick(Double.NaN, 40, 0));
        for (int i = 0; i < 60; i++) tick(106, 40, 0);
        assertEquals(0, tick(72, 40, 0));
        for (int i = 0; i < 60; i++) tick(106, 40, 0);
        assertEquals(0, tick(106, 40, 1));
        for (int i = 0; i < 190; i++) assertEquals(0, tick(112, 40, 1));
        for (int i = 0; i < 80; i++) tick(112, 40, 1);
        assertEquals(5000, tick(112, 40, 1));
    }

    @Test public void neverChasePermanentMixerOffsetOrReuseAStaleSlot() {
        for (int i = 0; i < 600; i++) tick(120, 50, 0);
        assertEquals(0, tick(120, 50, 0));
        for (int i = 0; i < 60; i++) tick(94, 50, 0);
        for (int i = 0; i < 60; i++) tick(106, 50, 0);
        assertEquals(5000, tick(106, 50, 0));
        governor.reset();
        assertEquals(0, governor.update(now, 98, 0));
    }

    @Test public void startupXrunsDoNotPinTheWholeSessionToHighBuffering() {
        tick(105, 0, 0);
        tick(105, 0, 1);
        tick(105, 0, 2);
        assertEquals(102, governor.targetMs());
        for (int i = 0; i < 400; i++) tick(105, 0, 2);
        assertEquals(102, governor.targetMs());
        for (int i = 0; i < 600; i++) tick(105, 40, 2);
        assertEquals(96, governor.targetMs());
        assertEquals(5000, tick(105, 40, 2));
        assertEquals(0, tick(105, 40, 3));
        for (int i = 0; i < 600; i++) tick(105, 40, 3);
        assertTrue(governor.targetMs() >= 99);
    }

    @Test public void doNotChaseTheMixerFloorSeenInTheAvd() {
        for (int i = 0; i < 100; i++) assertEquals(0, tick(95, 50, 0));
        for (int i = 0; i < 100; i++) tick(110, 50, 0);
        assertEquals(5000, tick(110, 50, 0));
        assertEquals(0, tick(91, 50, 0));
    }
}

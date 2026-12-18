package dev.livingroom.streamlab;

import static org.junit.Assert.*;
import org.junit.Test;

public class RefreshMonitorTest {
    // API 36 4K60 delivery regressions, first seconds of the 5-15 s window.
    // Deltas from the first snapshot: elapsed ms, VSYNC calls, decoded frames.
    private int retryCount(int[][] trace) {
        RefreshMonitor monitor = new RefreshMonitor();
        for (int[] point : trace) {
            monitor.retry(1_000_000_000L + point[0] * 1_000_000L, 60, 60.000004, point[1], point[2]);
        }
        return monitor.retries;
    }

    @Test public void replaysCapturedHalfRateAndNetworkStalls() {
        assertEquals(1, retryCount(new int[][]{ // TCP + PCM
                {0,0,0}, {282,9,17}, {555,17,32}, {834,25,50}, {1124,34,67},
                {1398,42,80}, {1681,51,100}, {1981,59,119}
        }));
        assertEquals(1, retryCount(new int[][]{ // TCP + Opus 5 ms
                {0,0,0}, {305,8,16}, {583,17,31}, {870,25,43}, {1156,34,58},
                {1486,42,81}, {1816,51,99}, {2096,59,117}, {2400,67,137}
        }));
        assertEquals(0, retryCount(new int[][]{ // two lost shards per group
                {0,0,0}, {284,15,12}, {549,31,23}, {814,46,36}, {1083,62,50},
                {1356,77,60}, {1629,93,70}, {1884,108,80}
        }));
    }

    @Test public void retryBudgetIsPerReceiver() {
        RefreshMonitor monitor = new RefreshMonitor();
        for (int i = 0; i < 90; i++)
            monitor.retry(1_000_000_000L + i * 500_000_000L, 60, 59.94, i * 15L, i * 30L);
        assertEquals(3, monitor.retries);
    }

    @Test public void halfRateRequiresSustainedVsyncLossWithHealthyDecode() {
        RefreshMonitor monitor = new RefreshMonitor();
        long now = 1_000_000_000L;
        assertFalse(monitor.retry(now, 60, 60, 0, 0));
        assertFalse(monitor.retry(now + 500_000_000L, 60, 60, 15, 15));
        assertFalse(monitor.retry(now + 1_000_000_000L, 60, 60, 30, 45));
        assertTrue(monitor.retry(now + 1_500_000_000L, 60, 60, 45, 75));
        assertFalse(monitor.retry(now + 2_000_000_000L, 60, 60, 60, 105));
        assertFalse(monitor.retry(now + 2_500_000_000L, 60, 60, 75, 135));
        assertFalse(monitor.retry(now + 3_000_000_000L, 60, 60, 105, 165));
        assertFalse(monitor.retry(now + 4_000_000_000L, 30, 60, 135, 195));
        assertFalse(monitor.retry(now + 5_000_000_000L, 60, 30, 165, 255));
    }
}

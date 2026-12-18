package dev.livingroom.streamlab;

import static org.junit.Assert.*;
import org.junit.Test;
import java.util.ArrayList;
import java.util.List;

public class VideoQueueTest {
    private final List<Integer> drops = new ArrayList<>();
    private final VideoQueue queue = new VideoQueue(4, 60, true, (f, reason) -> drops.add(reason));
    private int seq;
    private long now = 1_000_000_000L;
    private long target = now + 40_000_000L;
    private final RtpAssembler assembler = new RtpAssembler((unit, ts, first, idr) ->
            queue.offer(unit, new FrameTiming(ts, first, now), target));

    @Test public void inputWaitOnlyChargesTheHeadAndDoesNotDoubleCountBlockedTime() {
        send(0x65); send(0x41);
        assertNull(queue.pollReady(now + 1_000_000, false, false));
        assertNull(queue.pollReady(now + 7_000_000, true, false));
        VideoQueue.Frame first = queue.pollReady(now + 10_000_000, true, true);
        assertEquals(6_000_000, first.timing.noInputNs);
        assertEquals(3_000_000, first.timing.noCreditNs);
        first.data.close();
        VideoQueue.Frame next = queue.pollReady(now + 11_000_000, true, true);
        assertEquals(0, next.timing.noInputNs + next.timing.noCreditNs);
        next.data.close();
    }

    @Test public void backlogRequestsRecoveryBeforeOverflowAndCutsAtNextIdr() {
        target = 0;
        send(0x65); expect(1);
        send(0x41); send(0x41);
        now += 55_000_000L;
        assertTrue(queue.needsKeyframe(now));
        send(0x65);
        expect(4);
        assertFalse(queue.takeReset());
    }

    @Test public void stalledDecoderCanUseTwoExtraInputsThenReturnsToThree() {
        DecodeWindow window = new DecodeWindow(60);
        // Three submissions without an output, then another buffer is available.
        for (int i = 1; i <= 3; i++) window.submit(i, now);
        assertFalse(window.available(now + 12_000_000));
        assertTrue(window.available(now + 26_000_000));
        window.submit(4, now + 26_000_000);
        assertTrue(window.available(now + 27_000_000));
        window.submit(5, now + 27_000_000);
        assertFalse(window.available(now + 30_000_000));
        assertEquals(5, window.depth());
        window.output(2);
        assertFalse(window.available(now + 31_000_000));
        window.output(3);
        assertTrue(window.available(now + 32_000_000));
        window.clear();
        assertEquals(0, window.depth());
    }

    @Test public void decodedFramesFreeCapacityWithoutSurfaceCallbacks() {
        DecodeWindow window = new DecodeWindow();
        for (int i=1; i<=3; i++) window.submit(i, now);
        assertFalse(window.available(now));
        window.output(1);
        assertTrue(window.available(now));
        window.submit(4, now);
        window.output(1);
        assertFalse(window.available(now));
        assertTrue(window.available(now + 100_000_000L));
        window.clear();
        assertEquals(0,window.depth());
    }

    @Test public void lateVideoDoesNotStarveWhenTheAudioClockStaysAhead() {
        assertFalse(queue.skipOutput(now,now-80_000_000,0));
        assertTrue(queue.skipOutput(now,now-80_000_000,now-4_000_000));
        assertFalse(queue.skipOutput(now,now-80_000_000,now-36_000_000));
    }

    @Test public void omittedWholeFrameNeedsIdrButNotCodecFlush() {
        send(0x65); expect(1);
        send(0x41); queue.missingFrame();
        send(0x41);
        assertTrue(queue.needsKeyframe(now));
        send(0x65);
        assertFalse(queue.takeReset());
        expect(4);
        assertEquals(List.of(4,1),drops);
    }

    private void send(int nal) {
        seq++;
        byte[] packet = {(byte)128, (byte)224, 0, (byte)seq, 0,0,0,(byte)seq, 0,0,0,42, (byte)nal, 1};
        assembler.accept(packet, packet.length, now);
    }

    private void expect(long ts) {
        VideoQueue.Frame f = queue.poll(now);
        assertNotNull(f);
        try (RtpAssembler.AccessUnit unit = f.data) {
            assertTrue(unit.size() > 0);
            assertEquals(ts, f.timing.rtp);
        }
    }

    @Test public void expiredReferencesStayUntilSafeCut() {
        send(0x65);
        send(0x41);
        now += 70_000_000;
        assertTrue(queue.needsKeyframe(now));
        expect(1);
        send(0x41);
        target = now + 30_000_000;
        send(0x65);
        assertFalse(queue.needsKeyframe(now));
        expect(4);
        assertEquals(List.of(7,7), drops);
        assertFalse(queue.takeReset());
    }

    @Test public void fullQueueUsesExistingRestartBeforeDiscardingNewest() {
        send(0x65); send(0x41); send(0x65); send(0x41); send(0x41);
        expect(3); expect(4); expect(5);
        assertEquals(List.of(2, 2), drops);
        assertFalse(queue.needsKeyframe(now));
    }

    @Test public void hardOverflowAndLossRequireOneResetOnRecovery() {
        send(0x65);
        for (int i = 0; i < 4; i++) send(0x41);
        assertTrue(queue.needsKeyframe(now));
        assertFalse(queue.takeReset());
        send(0x41); send(0x65); send(0x41);
        assertNull(queue.poll(now));
        assertTrue(queue.takeReset());
        assertFalse(queue.takeReset());
        expect(7);
        queue.loss();
        send(0x41); send(0x65);
        assertTrue(queue.takeReset());
        expect(10);
        assertEquals(List.of(2,2,2,2,2,1,4,1), drops);
    }

    @Test public void staleClockUsesBoundedQueueDeadlineAndNoBlindRenderDrop() {
        target = 0;
        send(0x65); send(0x41); send(0x65);
        now += 81_000_000;
        expect(3);
        assertFalse(queue.tooLate(now, 0));
        assertFalse(queue.tooLate(now, now - 16_000_000));
        assertTrue(queue.tooLate(now, now - 17_000_000));
        queue.close();
        send(0x41);
        assertFalse(queue.hasFrames());
    }

    @Test public void backlogCanResumeAtCompleteIdrWithoutFlushingHealthyCodec() {
        send(0x65); expect(1);
        for (int i = 0; i < 5; i++) send(0x41);
        assertTrue(queue.needsKeyframe(now));
        send(0x65);
        assertFalse(queue.takeReset());
        expect(7);
    }

    @Test public void afterLossBareHevcIdrCannotResumeOrConsumeTheReset() {
        RtpAssembler hevc = new RtpAssembler((unit, ts, first, idr) ->
                queue.offer(unit, new FrameTiming(ts, first, now), target), true);
        queue.loss();
        hevcFrame(hevc, 1, 19);
        assertTrue(queue.needsKeyframe(now));
        assertFalse(queue.takeReset());
        hevcFrame(hevc, 2, 32,33,34,19);
        assertTrue(queue.takeReset());
        expect(2);
        assertFalse(queue.takeReset());
    }

    private void hevcFrame(RtpAssembler hevc, int ts, int... types) {
        for (int i = 0; i < types.length; i++) {
            byte[] packet = {(byte)128, (byte)(i == types.length - 1 ? 224 : 96), 0, (byte)++seq,
                    0,0,0,(byte)ts, 0,0,0,42, (byte)(types[i] << 1), 1, 2};
            hevc.accept(packet, packet.length, now);
        }
    }

    @Test public void controlKeepsFifoAndOriginalPresentationTolerance() {
        VideoQueue control = new VideoQueue(4, 60, false, (f, reason) -> fail("unexpected discard"));
        RtpAssembler avc = new RtpAssembler((unit, ts, first, idr) ->
                control.offer(unit, new FrameTiming(ts, first, now), target));
        for (int i = 1; i <= 2; i++) {
            byte[] packet = {(byte)128, (byte)224, 0,(byte)i, 0,0,0,(byte)i, 0,0,0,42, 0x65,1};
            avc.accept(packet, packet.length, now);
        }
        now += 200_000_000;
        assertFalse(control.needsKeyframe(now));
        VideoQueue.Frame first = control.poll(now);
        assertEquals(1, first.timing.rtp);
        first.data.close();
        assertFalse(control.tooLate(now, now - 99_000_000));
        assertTrue(control.tooLate(now, now - 101_000_000));
        control.close();
    }

    @Test public void replacingQueuedRecoveryPointStillResetsExactlyOnce() {
        send(0x65); expect(1);
        queue.loss();
        send(0x65); send(0x41);
        now += 50_000_000;
        target = now + 40_000_000;
        send(0x65); send(0x41);
        assertNull(queue.poll(now));
        assertTrue(queue.takeReset());
        expect(4);
        assertFalse(queue.takeReset());
        expect(5);
        assertEquals(List.of(7, 7), drops);
    }
}

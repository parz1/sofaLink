package dev.livingroom.streamlab;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import org.junit.Test;
import static org.junit.Assert.*;

public final class PcmStreamTest {
    @Test public void keepsCompleteRecentPacketsWithTheirOwnTimestamps() throws Exception {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(bytes);
        for (int i = 0; i < 7; ++i) {
            out.writeInt(0x4c485041);
            out.writeInt(1920);
            out.writeLong(i * 10_000_000L);
            out.writeLong(-i);
            out.writeByte(i);
            out.write(new byte[1919]);
        }
        PcmStream input = new PcmStream(new ByteArrayInputStream(bytes.toByteArray()), 48000);
        for (int i = 0; i < 7; ++i) {
            assertEquals(i >= 3, input.read());
            assertEquals(1920, input.length);
            assertEquals(i, input.pcm[0]);
            assertEquals(i * 10_000_000L, input.mediaNs);
            assertEquals(-i, input.videoOffsetNs);
        }
        assertThrows(EOFException.class, input::read);
    }

    @Test public void compressedBacklogUsesMediaDurationNotPcmBytes() throws Exception {
        for (int ms : new int[]{5,10}) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            DataOutputStream out = new DataOutputStream(bytes);
            for(int i=0;i<40/ms+2;i++) {
                out.writeInt(ms==5 ? 0x4c484f35 : 0x4c484f41);
                out.writeInt(12*ms);
                out.writeLong(i*ms*1_000_000L);
                out.writeLong(-7);
                out.write(new byte[12*ms]);
            }
            PcmStream input = new PcmStream(new ByteArrayInputStream(bytes.toByteArray()),48000);
            assertFalse(input.read());
            assertTrue(input.read());
            assertEquals(ms,input.opusMs);
            assertEquals(-7,input.videoOffsetNs);
            assertEquals(ms*1_000_000L,input.mediaNs);
            assertThrows(IllegalArgumentException.class,new PcmStream(new ByteArrayInputStream(bytes.toByteArray()),44100)::read);
        }
    }

    @Test public void trimOnlyCompleteQueuedRecordsBeforePreroll() throws Exception {
        for (int ms : new int[]{0, 5, 10}) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            DataOutputStream out = new DataOutputStream(bytes);
            int length = ms == 0 ? 1920 : ms * 12;
            for (int i=0; i<3; i++) {
                out.writeInt(ms == 0 ? 0x4c485041 : ms == 5 ? 0x4c484f35 : 0x4c484f41);
                out.writeInt(length);
                out.writeLong(i * 10_000_000L);
                out.writeLong(0);
                out.write(new byte[length]);
            }
            out.writeInt(123); // partial next header must not discard the last packet
            PcmStream input = new PcmStream(new ByteArrayInputStream(bytes.toByteArray()), 48000);
            assertFalse(input.read(true));
            assertFalse(input.read(true));
            assertTrue(input.read(true));
            assertEquals(20_000_000L, input.mediaNs);
            PcmStream start = new PcmStream(new ByteArrayInputStream(bytes.toByteArray()), 48000);
            assertFalse(start.readCoordinated(true, Double.NaN));
            assertFalse(start.readCoordinated(true, Double.NaN));
            assertTrue(start.readCoordinated(true, Double.NaN));
            assertEquals(20_000_000L, start.mediaNs);
            assertTrue(new PcmStream(new ByteArrayInputStream(bytes.toByteArray()), 48000).read());
        }
    }

    @Test public void coordinatedBacklogFollowsPlaybackReserveAndStaysBounded() throws Exception {
        for (int ms : new int[]{0, 5, 10}) {
            int duration = ms == 0 ? 10 : ms;
            int bytesPerPacket = ms == 0 ? 1920 : ms * 12;
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            DataOutputStream out = new DataOutputStream(bytes);
            for (int i = 0; i < 90 / duration; i++) {
                out.writeInt(ms == 0 ? 0x4c485041 : ms == 5 ? 0x4c484f35 : 0x4c484f41);
                out.writeInt(bytesPerPacket);
                out.writeLong(i * duration * 1_000_000L);
                out.writeLong(0);
                out.write(new byte[bytesPerPacket]);
            }
            // Cold AudioTrack blocked 81 ms. Even one 10 ms discard
            // below 100 ms reserve can push the mixer into an underrun.
            double[] reserves = {Double.NaN, 98, 109, 110, 120, 180};
            int[] keepMs = {80, 80, 80, 60, 60, 40};
            for (int j = 0; j < reserves.length; j++) {
                PcmStream input = new PcmStream(new ByteArrayInputStream(bytes.toByteArray()), 48000);
                for (int i = 0; i < 90 / duration; i++) {
                    assertEquals(i * duration >= 90 - keepMs[j], input.readCoordinated(false, reserves[j]));
                }
            }
        }
    }

    @Test public void shortBurstIsResampledWithoutSkippingEvenWithHighDeviceReserve() throws Exception {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(bytes);
        for (int i = 0; i < 3; i++) {
            out.writeInt(0x4c485041);
            out.writeInt(1920);
            out.writeLong(i * 10_000_000L);
            out.writeLong(0);
            out.write(new byte[1920]);
        }
        out.writeInt(0x4c485041);
        for (double reserve : new double[]{99, 114.5, 140}) {
            PcmStream input = new PcmStream(new ByteArrayInputStream(bytes.toByteArray()), 48000);
            for (int i = 0; i < 3; i++) {
                assertTrue(input.readCoordinated(false, reserve));
                assertEquals(i * 10_000_000L, input.mediaNs);
            }
        }
    }

    @Test public void rejectsMalformedAndTruncatedPackets() throws Exception {
        byte[] bytes = {0x4c,0x48,0x50,0x41,0,0,0,4,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1};
        assertThrows(EOFException.class, new PcmStream(new ByteArrayInputStream(bytes), 48000)::read);
        bytes[7] = 3;
        assertThrows(IllegalArgumentException.class, new PcmStream(new ByteArrayInputStream(bytes), 48000)::read);
        bytes[0] = 0;
        assertThrows(IllegalArgumentException.class, new PcmStream(new ByteArrayInputStream(bytes), 48000)::read);
    }
}

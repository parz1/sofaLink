package dev.livingroom.streamlab;
import java.util.ArrayList;
import java.util.List;

public final class RtpAssemblerTest {
    static byte[] packet(int seq,int timestamp,int source,boolean marker,int... payload) {
        byte[] p=new byte[12+payload.length];p[0]=(byte)128;p[1]=(byte)(96|(marker?128:0));
        p[2]=(byte)(seq>>8);p[3]=(byte)seq;
        for(int i=0;i<4;i++){p[4+i]=(byte)(timestamp>>(24-8*i));p[8+i]=(byte)(source>>(24-8*i));}
        for(int i=0;i<payload.length;i++)p[12+i]=(byte)payload[i];return p;
    }
    static void send(RtpAssembler a,byte[] p){a.accept(p,p.length,System.nanoTime());}
    static void check(boolean b,String message){if(!b)throw new AssertionError(message);}
    static byte[] take(RtpAssembler.AccessUnit unit) {
        try (unit) {
            java.nio.ByteBuffer target = java.nio.ByteBuffer.allocate(unit.size());
            unit.writeTo(target);
            return target.array();
        }
    }

    @org.junit.Test
    public void queuedFramesSurviveBufferReuse() {
        List<RtpAssembler.AccessUnit> frames = new ArrayList<>();
        RtpAssembler a = new RtpAssembler((data, ts, ns, idr) -> frames.add(data));
        send(a, packet(1, 1, 1, true, 0x65, 10, 11, 12));
        send(a, packet(2, 2, 1, true, 0x41, 13));
        frames.get(1).close();
        send(a, packet(3, 3, 1, true, 0x41, 14));
        send(a, packet(4, 4, 1, true, 0x41, 15));
        java.nio.ByteBuffer target = java.nio.ByteBuffer.allocate(14);
        frames.get(0).writeTo(target);
        frames.get(3).writeTo(target);
        check(java.util.Arrays.equals(target.array(), new byte[]{0,0,0,1,0x65,10,11,12,0,0,0,1,0x41,15}),
              "queued IDR is intact and a shorter frame has no stale tail");
        for (RtpAssembler.AccessUnit unit : frames) unit.close();
    }

    @org.junit.Test
    public void hevcRecoveryNeedsParameterSetsInTheCurrentIdr() {
        List<Boolean> restartable = new ArrayList<>();
        RtpAssembler assembler = new RtpAssembler((data, ts, ns, idr) -> {
            try (data) { restartable.add(data.canRestartDecoder()); }
        }, true);
        send(assembler, packet(1, 1, 1, false, 0x40, 1, 1));
        send(assembler, packet(2, 1, 1, false, 0x42, 1, 1));
        send(assembler, packet(3, 1, 1, false, 0x44, 1, 1));
        send(assembler, packet(4, 1, 1, true, 0x26, 1, 2));
        send(assembler, packet(5, 2, 1, true, 0x26, 1, 3));
        send(assembler, packet(6, 3, 1, false, 0x40, 1, 1));
        send(assembler, packet(7, 3, 1, true, 0x28, 1, 4));
        check(restartable.equals(java.util.Arrays.asList(true, false, false)),
              "periodic IDR is playable but must not trigger a flush after queue loss");
    }

    @org.junit.Test
    public void warmHevcOnlySkipsIdenticalCompleteSetsUntilFlush() {
        RtpAssembler.HevcConfig config = new RtpAssembler.HevcConfig();
        List<byte[]> frames = new ArrayList<>();
        RtpAssembler a = new RtpAssembler((data, ts, ns, idr) -> {
            try (data) {
                java.nio.ByteBuffer dst = java.nio.ByteBuffer.allocate(data.size());
                data.writeTo(dst, config);
                frames.add(java.util.Arrays.copyOf(dst.array(), dst.position()));
            }
        }, true);
        int seq = 0;
        for (int i = 0; i < 7; i++) {
            if (i == 3) config.clear();
            send(a, packet(++seq, i, 1, false, 0x46, 1, i));
            if (i != 4) send(a, packet(++seq, i, 1, false, 0x40, 1, 1));
            send(a, packet(++seq, i, 1, false, 0x42, 1, i == 4 ? 3 : i >= 2 ? 2 : 1));
            send(a, packet(++seq, i, 1, false, 0x44, 1, 1));
            send(a, packet(++seq, i, 1, true, 0x26, 1, i));
        }
        check(frames.get(0).length == 35, "startup");
        check(java.util.Arrays.equals(frames.get(1), new byte[]{0,0,0,1,0x46,1,1,0,0,0,1,0x26,1,1}),
                "keep the AUD and the entire new IDR");
        check(frames.get(2).length == 35 && frames.get(3).length == 35, "changed SPS or flush");
        check(frames.get(4).length == 28 && frames.get(5).length == 35, "partial update invalidates cache");
        check(frames.get(6).length == 14, "reuse resumes");
    }

    @org.junit.Test
    public void hevcFu() {
        List<byte[]> frames = new ArrayList<>();
        RtpAssembler a = new RtpAssembler((data, ts, ns, idr) -> frames.add(take(data)), true);
        send(a, packet(65535, 1, 1, false, 0x40, 1, 7));
        send(a, packet(0, 1, 1, false, 0x62, 1, 0x93, 8));
        send(a, packet(1, 1, 1, true, 0x62, 1, 0x53, 9));
        check(frames.size()==1 && java.util.Arrays.equals(frames.get(0),
            new byte[]{0,0,0,1,0x40,1,7,0,0,0,1,0x26,1,8,9}), "HEVC parameter sets and fragmented IDR");
        send(a, packet(2, 2, 1, true, 0x62, 1, 0x41, 7));
        check(a.needsKeyframe(), "orphan fragment invalidates the reference");
        send(a, packet(3, 3, 1, true, 2, 1, 8));
        check(frames.size()==1, "suppress predicted frame after loss");
        send(a, packet(4, 4, 1, true, 0x28, 1, 9));
        check(frames.size()==2 && !a.needsKeyframe(), "second IDR type recovers playback");
    }

    @org.junit.Test
    public void verify() {
        List<byte[]> frames=new ArrayList<>();
        RtpAssembler a=new RtpAssembler((data,ts,ns,idr)->frames.add(take(data)));
        check(a.needsKeyframe(),"startup requires a reference reset");
        send(a,packet(65535,1,1,true,0x65,11));
        check(frames.size()==1 && frames.get(0).length==6,"single IDR / Annex B");
        check(!a.needsKeyframe(),"valid IDR clears recovery demand");
        send(a,packet(0,2,1,false,0x7c,0x85,12));
        send(a,packet(1,2,1,true,0x7c,0x45,13));
        check(frames.size()==2 && frames.get(1)[4]==0x65 && frames.get(1).length==7,"FU-A / sequence wrap");
        send(a,packet(3,3,1,true,0x41,1));
        send(a,packet(4,4,1,true,0x41,1));
        a.expire(System.nanoTime()+3000000L);
        check(frames.size()==2 && a.lost==1,"loss suppresses predicted frames");
        check(a.needsKeyframe(),"loss exposes recovery demand without waiting for a delivered frame");
        send(a,packet(5,5,1,true,0x65,1));
        check(frames.size()==3,"IDR recovers after loss");
        check(!a.needsKeyframe(),"recovered IDR clears demand");
        send(a,packet(0,1,2,true,0x65,2));
        check(frames.size()==4 && a.lost==1,"SSRC restart resets sequence without artificial loss");
        send(a,packet(1,2,2,true,24,0,2,0x67,1,0,2,0x65,2));
        check(frames.size()==5 && frames.get(4).length==12,"STAP-A");
        send(a,packet(2,3,2,true,24,0,20,0x65));
        check(frames.size()==5 && a.damagedFrames>0,"invalid STAP-A discarded");
        send(a,packet(3,4,2,true,0x7c,0x45,1));
        check(frames.size()==5,"FU-A end without start discarded");
        a.accept(new byte[2],2,0);
        check(a.malformed==1,"short packet rejected");
        int before=frames.size();long now=System.nanoTime();
        byte[] head=packet(4,5,2,false,0x7c,0x85,10);
        byte[] tail=packet(5,5,2,true,0x7c,0x45,11);
        a.accept(tail,tail.length,now);a.accept(head,head.length,now+500000);
        check(frames.size()==before+1,"bounded packet reordering recovers FU-A");
        System.out.println("PASS: single NAL, FU-A, STAP-A, sequence wrap, loss/IDR recovery, SSRC restart, malformed packets, bounded reordering");
    }
}

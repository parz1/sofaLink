package dev.livingroom.streamlab;

import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.ArrayList;
import java.util.Arrays;

/** RFC 6184 AVC or RFC 7798 HEVC single NAL / FU without DONL. At most 8 out-of-order packets / 2 ms; loss discards AU and waits for IDR. */
public final class RtpAssembler {
    /** The sink owns each completed unit until it is copied into MediaCodec or discarded. */
    public interface Sink { void frame(AccessUnit annexB, long timestamp, long firstPacketNs, boolean idr); }

    /** One decoder generation. Only reuse a contiguous, byte-identical VPS/SPS/PPS. */
    static final class HevcConfig {
        private byte[] cached;
        void clear() { cached = null; }

        boolean reuse(byte[] bytes, int start, int end) {
            if (cached != null && cached.length == end - start) {
                int i = 0;
                while (i < cached.length && cached[i] == bytes[start + i]) i++;
                if (i == cached.length) return true;
            }
            cached = Arrays.copyOfRange(bytes, start, end);
            return false;
        }
    }

    private static final class Buffer extends ByteArrayOutputStream {
        private int sets, start, end;

        @Override public void reset() {
            super.reset();
            sets = start = end = 0;
        }

        // Record NAL boundaries during assembly, without scanning a 4K frame.
        void parameter(int type, int offset, boolean first) {
            if (first) {
                if (sets == 0) start = offset;
                if (type != 32 + sets || (sets > 0 && offset != end)) sets = -1;
                else sets++;
            }
            end = count;
        }

        void put(ByteBuffer target, HevcConfig config, boolean restartable) {
            if (config != null && sets != 0) {
                if (!restartable || sets != 3 || end >= count || end - start > 4096) config.clear();
                else if (config.reuse(buf, start, end)) {
                    target.put(buf, 0, start);
                    target.put(buf, end, count - end);
                    return;
                }
            }
            put(target);
        }

        Buffer() { super(128 * 1024); }
        void put(ByteBuffer target) { target.put(buf, 0, count); }
        boolean reusable() { return buf.length <= 512 * 1024; }
    }

    public static final class AccessUnit implements AutoCloseable {
        private final ArrayBlockingQueue<Buffer> pool;
        private Buffer buffer;
        private final boolean restartable;

        private AccessUnit(ArrayBlockingQueue<Buffer> pool, Buffer buffer, boolean restartable) {
            this.pool = pool;
            this.buffer = buffer;
            this.restartable = restartable;
        }

        public boolean canRestartDecoder() { return restartable; }
        public int size() { return buffer.size(); }
        public void writeTo(ByteBuffer target) { buffer.put(target); }
        void writeTo(ByteBuffer target, HevcConfig config) { buffer.put(target, config, restartable); }

        @Override public void close() {
            Buffer owned = buffer;
            buffer = null;
            if (owned != null && owned.reusable()) {
                owned.reset();
                pool.offer(owned);
            }
        }
    }

    private final Sink sink;
    private final ArrayBlockingQueue<Buffer> pool = new ArrayBlockingQueue<>(6);
    private Buffer au = new Buffer();
    private int expected = -1;
    private long timestamp = -1, firstNs, ssrc = -1;
    private boolean bad, idr, fragmented;
    private volatile boolean waitingIdr = true;
    public boolean needsKeyframe() { return waitingIdr; }
    public long packets, lost, damagedFrames, malformed;
    private static final int MAX_AU = 2 * 1024 * 1024;
    private static final class Pending {
        final byte[] packet; final long time; final int seq;
        Pending(byte[] packet,long time,int seq){this.packet=packet;this.time=time;this.seq=seq;}
    }
    private final ArrayList<Pending> pending=new ArrayList<>();
    private final boolean hevc;
    private int fragmentHeader;
    private int parameterSets;
    public RtpAssembler(Sink sink) { this(sink, false); }
    public RtpAssembler(Sink sink, boolean hevc) { this.sink = sink; this.hevc = hevc; }

    private void hevcNal(byte[] b, int p, int end) {
        if (end-p < 3 || (b[p]&128)!=0 || (b[p+1]&7)==0) { bad=true; return; }
        int type = (b[p]&126)>>1;
        int offset = au.size();
        boolean first = !fragmented;
        if (type < 48 && !fragmented) {
            prefix();
            au.write(b,p,end-p);
        } else if (type == 49 && end-p > 3) {
            int fu = b[p+2]&255;
            boolean start = (fu&128)!=0, finish = (fu&64)!=0;
            type = fu&63;
            int header = ((b[p]&1) | (type<<1))<<8 | (b[p+1]&255);
            if (type >= 48 || (start && finish) || start == fragmented ||
                    (!start && fragmentHeader != header)) { bad=true; return; }
            if (start) {
                prefix();
                au.write(header>>8);
                au.write(header);
                fragmentHeader = header;
            }
            fragmented = !finish;
            au.write(b,p+3,end-p-3);
        } else { bad=true; return; }
        if (type >= 32 && type <= 34) {
            parameterSets |= 1 << (type - 32);
            au.parameter(type, offset, first);
        }
        idr |= type==19 || type==20;
    }
    private void prefix() { au.write(0); au.write(0); au.write(0); au.write(1); }
    private int u16(byte[] b, int p) { return ((b[p]&255)<<8)|(b[p+1]&255); }
    public void accept(byte[] b, int n, long now) {
        if(n<12) {process(b,n,now);return;}
        long source=((long)(b[8]&255)<<24)|((long)(b[9]&255)<<16)|((b[10]&255)<<8)|(b[11]&255);
        if(source!=ssrc) {pending.clear();process(b,n,now);return;}
        expire(now);
        int seq=u16(b,2),distance=(seq-expected)&65535;
        if(expected>=0 && distance>0 && distance<=8 && pending.size()<8) {
            for(Pending item:pending)if(item.seq==seq)return;
            pending.add(new Pending(Arrays.copyOf(b,n),now,seq));return;
        }
        process(b,n,now);drain();
    }
    void discontinuity() {
        pending.clear();
        expected = -1;
        timestamp = -1;
        waitingIdr = true;
        au.reset();
        damagedFrames++;
    }

    public void expire(long now) {
        if(pending.isEmpty())return;
        long oldest=Long.MAX_VALUE;for(Pending item:pending)oldest=Math.min(oldest,item.time);
        if(now-oldest<2000000L)return;
        Pending next=null;
        for(Pending item:pending)if(next==null || ((item.seq-expected)&65535)<((next.seq-expected)&65535))next=item;
        pending.remove(next);process(next.packet,next.packet.length,next.time);drain();
    }
    private void drain() {
        boolean found;
        do {
            found=false;
            for(int i=0;i<pending.size();i++)if(pending.get(i).seq==expected) {
                Pending next=pending.remove(i);process(next.packet,next.packet.length,next.time);found=true;break;
            }
        } while(found);
    }
    private void process(byte[] b,int n,long now) {
        if (n < 12 || (b[0]&192) != 128 || (b[1]&127) != 96) { malformed++; return; }
        int p = 12 + (b[0]&15)*4;
        if (p > n) { malformed++; return; }
        if ((b[0]&16) != 0) {
            if (p+4 > n) { malformed++; return; }
            p += 4 + u16(b,p+2)*4;
        }
        int end = n;
        if ((b[0]&32) != 0) end -= b[n-1]&255;
        if (p >= end || end > n) { malformed++; return; }
        int sequence = u16(b,2);
        long ts = ((long)(b[4]&255)<<24)|((long)(b[5]&255)<<16)|((b[6]&255)<<8)|(b[7]&255);
        long source = ((long)(b[8]&255)<<24)|((long)(b[9]&255)<<16)|((b[10]&255)<<8)|(b[11]&255);
        if(source!=ssrc) {
            ssrc=source; expected=-1; timestamp=-1; au.reset(); waitingIdr=true; fragmented=false;
        }
        packets++;
        boolean gap = expected >= 0 && expected != sequence;
        if (gap) {
            int distance = (sequence-expected)&65535;
            if (distance > 32768) return; // late/duplicate packet, never rewind sequence
            lost += distance;
            waitingIdr = true;
        }
        expected = (sequence+1)&65535;
        if (ts != timestamp) {
            if (au.size() > 0) { damagedFrames++; waitingIdr = true; }
            au.reset(); timestamp=ts; firstNs=now; bad=false; idr=false; fragmented=false;
            parameterSets=0;
        }
        if (gap) bad=true;
        firstNs=Math.min(firstNs,now);
        int type = b[p]&31;
        if (hevc) hevcNal(b,p,end);
        else if (type >= 1 && type <= 23) {
            if (fragmented) bad=true;
            prefix(); au.write(b,p,end-p); idr |= type==5;
        } else if (type==24) {
            p++;
            while (p+2 <= end) {
                int size=u16(b,p); p+=2;
                if (size==0 || p+size>end) { bad=true; break; }
                prefix(); au.write(b,p,size); idr |= (b[p]&31)==5; p+=size;
            }
            if (p!=end) bad=true;
        } else if (type==28 && p+2 < end) {
            int header=b[p+1]&255;
            if ((header&128)!=0) {
                if (fragmented) bad=true;
                prefix(); au.write((b[p]&224)|(header&31)); fragmented=true; idr |= (header&31)==5;
            } else if (!fragmented) bad=true;
            au.write(b,p+2,end-p-2);
            if ((header&64)!=0) fragmented=false;
        } else bad=true;
        if (au.size()>MAX_AU) { bad=true; au.reset(); }
        if ((b[1]&128)!=0) {
            if (bad || fragmented || au.size()==0) { damagedFrames++; waitingIdr=true; }
            else if (!waitingIdr || idr) {
                waitingIdr=false;
                // HEVC can omit repeated parameters during uninterrupted playback.
                // After a flush wait for the requested IDR with VPS, SPS and PPS.
                AccessUnit completed = new AccessUnit(pool, au, idr && (!hevc || parameterSets == 7));
                au = pool.poll();
                if (au == null) au = new Buffer();
                sink.frame(completed, timestamp, firstNs, idr);
            }
            au.reset(); fragmented=false; parameterSets=0;
        }
    }
}
